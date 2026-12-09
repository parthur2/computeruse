use super::{SearchOptions, SearchOutput, grep_search};
use crate::computeruse::search_content;
use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

struct TestTree {
    root: PathBuf,
}

impl TestTree {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "llmflow-search-test-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("time")
                .as_nanos()
        ));
        fs::create_dir_all(&root).expect("root");
        fs::create_dir_all(root.join("src")).expect("src");
        fs::write(
            root.join("src/main.rs"),
            "fn main() { println!(\"Hello\") }",
        )
        .expect("main");
        fs::write(
            root.join("src/lib.rs"),
            "pub fn add(a: i32, b: i32) -> i32 { a + b }",
        )
        .expect("lib");
        fs::write(root.join("README.md"), "# Hello Project\nThis is a test.").expect("readme");
        fs::write(root.join(".gitignore"), "ignored.txt\n").expect("gitignore");
        fs::write(root.join("ignored.txt"), "secret Hello").expect("ignored");
        Self { root }
    }

    fn cleanup(&self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn searches_regex_literal_smart_case_and_case_sensitive() {
    let tree = TestTree::new();
    // literal
    let opts = SearchOptions {
        pattern: "Hello".into(),
        literal: true,
        output: SearchOutput::Matches,
        ..SearchOptions::default()
    };
    let report = grep_search(&tree.root, &opts).expect("search");
    assert!(report.text.contains("main.rs"));
    // smart-case：模式全小写 → 大小写不敏感，应命中 Hello
    let opts = SearchOptions {
        pattern: "hello".into(),
        literal: true,
        output: SearchOutput::Matches,
        ..SearchOptions::default()
    };
    let report = grep_search(&tree.root, &opts).expect("search");
    assert!(
        report.text.contains("Hello"),
        "smart-case 全小写应大小写不敏感"
    );
    // smart-case：模式含大写 → 区分大小写，不应命中小写 hello
    let opts = SearchOptions {
        pattern: "HELLO".into(),
        literal: true,
        output: SearchOutput::Matches,
        ..SearchOptions::default()
    };
    let report = grep_search(&tree.root, &opts).expect("search");
    assert!(
        !report.text.contains("Hello"),
        "smart-case 含大写应区分大小写"
    );
    // regex
    let opts = SearchOptions {
        pattern: r"fn\s+\w+".into(),
        output: SearchOutput::Matches,
        ..SearchOptions::default()
    };
    let report = grep_search(&tree.root, &opts).expect("search");
    assert!(
        report.text.contains("fn main"),
        "regex 应命中：{}",
        report.text
    );
    tree.cleanup();
}

#[test]
fn gitignore_and_hardcoded_skips_apply() {
    let tree = TestTree::new();
    let opts = SearchOptions {
        pattern: "Hello".into(),
        literal: true,
        output: SearchOutput::Matches,
        ..SearchOptions::default()
    };
    let report = grep_search(&tree.root, &opts).expect("search");
    // ignored.txt 被 .gitignore 排除，虽然内容含 Hello
    assert!(
        !report.text.contains("ignored.txt"),
        "gitignore 应剪枝：{}",
        report.text
    );
    tree.cleanup();
}

#[test]
fn glob_and_max_matches_apply() {
    let tree = TestTree::new();
    // glob 只搜 .rs
    let opts = SearchOptions {
        pattern: "fn".into(),
        glob: Some("*.rs".into()),
        output: SearchOutput::Matches,
        ..SearchOptions::default()
    };
    let report = grep_search(&tree.root, &opts).expect("search");
    assert!(report.text.contains("main.rs"));
    assert!(!report.text.contains("README"), "glob 应过滤非 rs 文件");
    // max_matches=1 短路
    let opts = SearchOptions {
        pattern: "a".into(),
        literal: true,
        max_matches: 1,
        output: SearchOutput::Matches,
        ..SearchOptions::default()
    };
    let report = grep_search(&tree.root, &opts).expect("search");
    assert!(report.matched <= 1, "max_matches 应短路");
    tree.cleanup();
}

#[test]
fn search_content_preserves_contract() {
    let tree = TestTree::new();
    let results = search_content(&tree.root, "Hello").expect("search");
    assert!(!results.is_empty(), "应命中内容");
    // 并行搜索顺序不确定：验证结果集中存在 main.rs 命中，且所有结果都含关键字。
    let main_hit = results.iter().any(|r| r.path.contains("main.rs"));
    assert!(main_hit, "应包含 main.rs 命中");
    for result in &results {
        assert!(result.content.contains("Hello"), "结果应含关键字");
        assert!(result.line > 0, "应含行号");
    }
    tree.cleanup();
}

#[test]
fn glob_pattern_in_regex_position_returns_guidance() {
    // A-24 修复：用户把 *.md 这类 glob 误当正则传入 pattern 时的错误引导。
    let tree = TestTree::new();
    let opts = SearchOptions {
        pattern: "*.md".to_owned(),
        literal: false,
        ..SearchOptions::default()
    };
    let error = grep_search(&tree.root, &opts).expect_err("正则无效应报错");
    let message = error.to_string();
    assert!(
        message.contains("glob"),
        "应提示 glob 引导（glob 放 glob 参数）：{message}"
    );
    assert!(
        message.contains("literal=true"),
        "应提示 literal=true：{message}"
    );
    // 正确的 glob 用法：pattern 填内容正则 + glob 做文件过滤。
    let ok_opts = SearchOptions {
        pattern: "Hello".to_owned(),
        glob: Some("*.md".to_owned()),
        ..SearchOptions::default()
    };
    let report = grep_search(&tree.root, &ok_opts).expect("正确用法可搜");
    assert!(report.text.contains("README.md"), "glob 过滤后应命中 md");
    tree.cleanup();
}

#[test]
fn skip_binary_filters_binary_files() {
    let tree = TestTree::new();
    // 创建一个二进制文件（含 null 字节）
    let bin_path = tree.root.join("src").join("data.bin");
    let mut bin_data = vec![0x7F, b'E', b'L', b'F']; // ELF header
    bin_data.extend_from_slice(&[0u8; 100]); // null padding
    bin_data.extend_from_slice(b"search_term");
    fs::write(&bin_path, &bin_data).expect("write bin");

    // skip_binary=true（默认）：不应匹配二进制文件
    let opts = SearchOptions {
        pattern: "search_term".into(),
        literal: true,
        skip_binary: true,
        ..SearchOptions::default()
    };
    let report = grep_search(&tree.root, &opts).expect("search");
    assert!(
        !report.text.contains("data.bin"),
        "skip_binary=true 应排除二进制文件：{}",
        report.text
    );

    // skip_binary=false：应匹配二进制文件
    let opts = SearchOptions {
        pattern: "search_term".into(),
        literal: true,
        skip_binary: false,
        ..SearchOptions::default()
    };
    let report = grep_search(&tree.root, &opts).expect("search");
    assert!(
        report.text.contains("data.bin"),
        "skip_binary=false 应包含二进制文件：{}",
        report.text
    );

    tree.cleanup();
}
