//! fancy-regex 的 `grep_matcher::Matcher` 适配（预留）+ 收集匹配的 MatchSink。
use std::path::PathBuf;

use grep_matcher::{Match, Matcher};
use grep_searcher::{Sink, SinkFinish, SinkMatch};

use super::types::SearchOutput;

/// A-25：fancy-regex 的 `grep_matcher::Matcher` 适配（环视/反向引用，免 C 工具链）。
/// 与 rg `-P` 接近但非 100% 等价（fancy-regex 语法差异）。
/// 目前未启用（auto 引擎通过 needs_fancy 检测，仅正则语法触发时自动切换；此处预留给后续增强）。
#[allow(dead_code)]
struct FancyMatcher {
    regex: fancy_regex::Regex,
}

#[derive(Debug)]
#[allow(dead_code)]
struct FancyError(String);

impl std::fmt::Display for FancyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for FancyError {}

impl Matcher for FancyMatcher {
    type Captures = grep_matcher::NoCaptures;
    type Error = FancyError;

    fn find_at(&self, haystack: &[u8], at: usize) -> Result<Option<Match>, Self::Error> {
        // fancy-regex 仅接受合法 UTF-8；非 UTF-8 内容按无匹配处理（fancy 引擎已知局限）。
        // r35: 字节数组切片（非字符串），无字符边界 panic
        let text = match std::str::from_utf8(&haystack[at.min(haystack.len())..]) {
            Ok(text) => text,
            Err(_) => return Ok(None),
        };
        let offset = at.min(haystack.len());
        let found = self
            .regex
            .find(text)
            .map_err(|error| FancyError(error.to_string()))?;
        Ok(found.map(|m| Match::new(offset + m.start(), offset + m.end())))
    }

    fn capture_count(&self) -> usize {
        0
    }

    fn new_captures(&self) -> Result<Self::Captures, Self::Error> {
        Ok(grep_matcher::NoCaptures::new())
    }
}

/// 收集匹配的 sink：支持三种 output 与 max_matches 短路。
pub(super) struct MatchSink {
    pub(super) lines: Vec<String>,
    pub(super) structured: Vec<(String, usize, String)>,
    pub(super) matched: usize,
    pub(super) max_matches: usize,
    pub(super) output: SearchOutput,
    pub(super) truncated: bool,
    pub(super) current_file: Option<PathBuf>,
}

impl Sink for MatchSink {
    type Error = Box<dyn std::error::Error>;

    fn matched(
        &mut self,
        _searcher: &grep_searcher::Searcher,
        mat: &SinkMatch<'_>,
    ) -> Result<bool, Self::Error> {
        if self.matched >= self.max_matches {
            self.truncated = true;
            return Ok(false);
        }
        let path = self
            .current_file
            .as_deref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        match self.output {
            SearchOutput::Count => {
                self.matched += 1;
            }
            SearchOutput::Files => {
                self.matched += 1;
            }
            SearchOutput::Matches | SearchOutput::Json => {
                let line = mat.line_number().unwrap_or(0);
                let content = String::from_utf8_lossy(mat.bytes()).trim_end().to_owned();
                self.lines.push(format!("{path}:{line}:{content}"));
                self.structured.push((path, line as usize, content));
                self.matched += 1;
            }
        }
        Ok(self.matched < self.max_matches)
    }

    fn begin(&mut self, _searcher: &grep_searcher::Searcher) -> Result<bool, Self::Error> {
        Ok(self.matched < self.max_matches)
    }

    fn finish(
        &mut self,
        _searcher: &grep_searcher::Searcher,
        _finish: &SinkFinish,
    ) -> Result<(), Self::Error> {
        Ok(())
    }
}
