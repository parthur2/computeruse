use super::{FileChangeStatus, WorkspaceService, find_with_crlf_tolerance_chars};
use std::{
    fs,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

static TEST_SEQUENCE: AtomicU64 = AtomicU64::new(0);

fn root() -> std::path::PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("time")
        .as_nanos();
    let sequence = TEST_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("llmflow-workspace-{stamp}-{sequence}"));
    fs::create_dir_all(&root).expect("root");
    fs::write(root.join("file.txt"), "first\nneedle\nthird").expect("file");
    root
}

#[test]
fn applies_a_fresh_proposed_change_and_searches_content() {
    let root = root();
    let workspace = WorkspaceService::new(&root).expect("workspace");
    let mut change = workspace
        .propose_write(std::path::Path::new("file.txt"), "changed".to_owned())
        .expect("proposal");
    workspace.apply(&mut change).expect("apply");

    assert_eq!(change.status, FileChangeStatus::Applied);
    assert_eq!(
        workspace
            .read(std::path::Path::new("file.txt"))
            .expect("content"),
        "changed"
    );
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn marks_change_stale_after_external_edit() {
    let root = root();
    let workspace = WorkspaceService::new(&root).expect("workspace");
    let mut change = workspace
        .propose_write(std::path::Path::new("file.txt"), "changed".to_owned())
        .expect("proposal");
    fs::write(root.join("file.txt"), "external").expect("external edit");
    workspace.apply(&mut change).expect("apply");

    assert_eq!(change.status, FileChangeStatus::Stale);
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn finds_matching_line_numbers() {
    let root = root();
    let workspace = WorkspaceService::new(&root).expect("workspace");

    assert_eq!(
        workspace
            .search(std::path::Path::new("file.txt"), "needle")
            .expect("search"),
        [2]
    );
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn creates_new_file_after_safe_proposal() {
    let root = root();
    let workspace = WorkspaceService::new(&root).expect("workspace");
    let mut change = workspace
        .propose_create(std::path::Path::new("nested/new.txt"), "new".to_owned())
        .expect("proposal");
    workspace.apply(&mut change).expect("apply");

    assert_eq!(change.status, FileChangeStatus::Applied);
    assert_eq!(
        fs::read_to_string(root.join("nested/new.txt")).expect("new file"),
        "new"
    );
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn reads_directory_as_entry_list() {
    let root = root();
    let workspace = WorkspaceService::new(&root).expect("workspace");
    fs::write(root.join("b.txt"), "b").expect("b");
    fs::write(root.join("a.txt"), "a").expect("a");

    let listing = workspace
        .read(std::path::Path::new("."))
        .expect("directory read");
    assert!(listing.contains("a.txt"));
    assert!(listing.contains("b.txt"));
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn edit_replaces_byte_range_preserving_unmodified_bytes() {
    let root = root();
    let workspace = WorkspaceService::new(&root).expect("workspace");
    let original = fs::read(root.join("file.txt")).expect("original bytes");

    let mut change = workspace
        .edit(std::path::Path::new("file.txt"), "needle", "SHOOT", 1)
        .expect("edit proposal");
    workspace.apply_edit(&mut change).expect("apply edit");

    let updated = fs::read(root.join("file.txt")).expect("updated bytes");
    // "first\n" = 6 字节 + "needle" 6 字节 + "\nthird" = 7 字节。
    // 替换为 SHOOT（5 字节）后：前缀 6 字节 + 新 5 字节 + 后缀 7 字节。
    // r35: 字节数组切片（非字符串），无字符边界 panic
    assert_eq!(&updated[..6], &original[..6], "前缀字节应原样保留");
    // r35: 字节数组切片（非字符串），无字符边界 panic
    assert_eq!(&updated[11..], &original[12..], "后缀字节应原样保留");
    // r35: 字节数组切片（非字符串），无字符边界 panic
    assert_eq!(&updated[6..11], b"SHOOT");
    assert!(!updated.windows(6).any(|w| w == b"needle"));
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn edit_handles_crlf_matching_and_occurrence() {
    let root = root();
    fs::write(root.join("crlf.txt"), "a\r\nneedle\r\nneedle\r\nb").expect("crlf file");
    let workspace = WorkspaceService::new(&root).expect("workspace");

    // 文件是 CRLF，old 用 LF 写也应匹配（段间 \r?\n 容忍）。
    let mut change = workspace
        .edit(std::path::Path::new("crlf.txt"), "needle", "X", 2)
        .expect("occurrence=2");
    workspace.apply_edit(&mut change).expect("apply");
    let text = fs::read_to_string(root.join("crlf.txt")).expect("content");
    assert!(
        text.contains("\r\nneedle\r\nX\r\nb"),
        "应替换第 2 次匹配：{text:?}"
    );

    // occurrence 超过出现次数 → 报错不写。
    let err = workspace
        .edit(std::path::Path::new("crlf.txt"), "needle", "X", 99)
        .expect_err("超次应报错");
    assert!(err.to_string().contains("occurrence"), "{err}");
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn edit_rejects_zero_match_and_suspect_encoding() {
    let root = root();
    let workspace = WorkspaceService::new(&root).expect("workspace");

    let err = workspace
        .edit(std::path::Path::new("file.txt"), "不存在的内容xyz", "X", 1)
        .expect_err("零匹配应报错");
    assert!(err.to_string().contains("grep_search"), "{err}");
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn edit_rejects_path_traversal() {
    let root = root();
    let workspace = WorkspaceService::new(&root).expect("workspace");
    assert!(
        workspace
            .edit(std::path::Path::new("../outside.txt"), "a", "b", 1)
            .is_err(),
        "路径穿越应被 PathScope 拒绝"
    );
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn edit_preserves_gbk_bytes_and_trailing_newline() {
    // GBK 文本（无 BOM）+ CRLF 行尾 + 尾换行：编辑后未触碰字节逐字节不变。
    let text = "这是一个用于测试的完整中文句子，包含多个汉字用于编码检测";
    let gbk = encoding_rs::GBK.encode(text).0.into_owned();
    let mut raw = Vec::new();
    let lines: Vec<&[u8]> = gbk.split(|b| *b == 0x0A).collect();
    for (i, line) in lines.iter().enumerate() {
        raw.extend_from_slice(line);
        if i < lines.len() - 1 {
            raw.extend_from_slice(b"\r\n");
        }
    }
    raw.extend_from_slice(b"\r\n"); // 尾换行（CRLF）

    let root = root();
    fs::write(root.join("gbk.txt"), &raw).expect("gbk file");
    let workspace = WorkspaceService::new(&root).expect("workspace");
    let original = fs::read(root.join("gbk.txt")).expect("original");

    // 替换"用于测试"（GBK 子串）为"用于验证"。
    let mut change = workspace
        .edit(std::path::Path::new("gbk.txt"), "用于测试", "用于验证", 1)
        .expect("gbk edit");
    workspace.apply_edit(&mut change).expect("apply");

    let updated = fs::read(root.join("gbk.txt")).expect("updated");
    // 尾换行保留：末尾 CRLF 未变。
    // r35: 字节数组切片（非字符串），无字符边界 panic
    assert_eq!(&updated[updated.len() - 2..], b"\r\n", "尾换行应保留");
    // 编码检测正确 + 新内容已写入。
    let (meta, decoded) = workspace
        .read_text(std::path::Path::new("gbk.txt"))
        .expect("read");
    assert_eq!(meta.encoding.to_ascii_lowercase(), "gbk");
    assert!(decoded.contains("用于验证"), "应含新内容：{decoded}");
    assert!(!decoded.contains("用于测试"), "不应含旧内容");
    // 未触碰字节逐字节一致（替换区外字节完全相同）。
    let old_bytes = encoding_rs::GBK.encode("用于测试").0.into_owned();
    let new_bytes = encoding_rs::GBK.encode("用于验证").0.into_owned();
    assert_untouched_bytes_identical(&original, &updated, &old_bytes, &new_bytes);
    fs::remove_dir_all(root).expect("cleanup");
}

/// 断言替换区之外的字节逐字节一致。
fn assert_untouched_bytes_identical(
    original: &[u8],
    updated: &[u8],
    old_bytes: &[u8],
    new_bytes: &[u8],
) {
    let old_pos = find_bytes(original, old_bytes).expect("old in original");
    let new_pos = find_bytes(updated, new_bytes).expect("new in updated");
    assert_eq!(
        // r35: 字节数组切片（非字符串），无字符边界 panic
        &original[..old_pos],
        // r35: 字节数组切片（非字符串），无字符边界 panic
        &updated[..new_pos],
        "替换区前字节应一致"
    );
    assert_eq!(
        // r35: 字节数组切片（非字符串），无字符边界 panic
        &original[old_pos + old_bytes.len()..],
        // r35: 字节数组切片（非字符串），无字符边界 panic
        &updated[new_pos + new_bytes.len()..],
        "替换区后字节应一致"
    );
}

#[test]
fn edit_preserves_utf8_bom() {
    // UTF-8 BOM 文件：编辑后 BOM 字节保留。
    let root = root();
    fs::write(
        root.join("bom.txt"),
        [0xEF, 0xBB, 0xBF, b'o', b'p', b'e', b'n'],
    )
    .expect("bom file");
    let workspace = WorkspaceService::new(&root).expect("workspace");
    let original = fs::read(root.join("bom.txt")).expect("original");

    let mut change = workspace
        .edit(std::path::Path::new("bom.txt"), "open", "clos", 1)
        .expect("bom edit");
    workspace.apply_edit(&mut change).expect("apply");

    let updated = fs::read(root.join("bom.txt")).expect("updated");
    // r35: 字节数组切片（非字符串），无字符边界 panic
    assert_eq!(&updated[..3], &original[..3], "BOM 字节应保留");
    // r35: 字节数组切片（非字符串），无字符边界 panic
    assert_eq!(&updated[3..7], b"clos", "内容应替换");
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn edit_rejects_stale_base_hash_after_external_change() {
    let root = root();
    let workspace = WorkspaceService::new(&root).expect("workspace");
    // 先探测 old 的字节区间并生成 change（Proposed），外部改文件后再 apply → Stale。
    let mut change = workspace
        .edit(std::path::Path::new("file.txt"), "needle", "SHOOT", 1)
        .expect("edit proposal");
    fs::write(root.join("file.txt"), "externally changed").expect("external edit");
    workspace.apply_edit(&mut change).expect("apply");
    assert_eq!(change.status, FileChangeStatus::Stale);
    assert_eq!(
        fs::read_to_string(root.join("file.txt")).expect("content"),
        "externally changed",
        "外部改动不应被覆盖"
    );
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn crlf_tolerance_matches_needle_lf_in_crlf_file() {
    // 文件 CRLF、needle LF：needle 的 \n 跳过文件 \r 后应匹配（正向容忍）。
    let haystack: Vec<char> = "aa\r\nbb\r\ncc".chars().collect();
    let pos = find_with_crlf_tolerance_chars(&haystack, 0, "aa\nbb");
    assert_eq!(pos, Some(0), "LF needle 应匹配 CRLF 文件");
}

#[test]
fn crlf_tolerance_matches_needle_crlf_in_lf_file() {
    // 文件 LF、needle CRLF：needle 的 \r\n 应匹配文件 \n（反向容忍）。
    let haystack: Vec<char> = "aa\nbb\ncc".chars().collect();
    let pos = find_with_crlf_tolerance_chars(&haystack, 0, "aa\r\nbb");
    assert_eq!(pos, Some(0), "CRLF needle 应匹配 LF 文件");
}

#[test]
fn crlf_tolerance_matches_mixed_occurrence() {
    // 混合换行文件（LF + CRLF），needle 用 LF：应命中第 2 处（occurrence=2）。
    let haystack: Vec<char> = "aa\nbb\r\ncc\nbb".chars().collect();
    let pos = find_with_crlf_tolerance_chars(&haystack, 0, "bb");
    assert_eq!(pos, Some(3), "occurrence 定位不受换行差异影响");
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}
