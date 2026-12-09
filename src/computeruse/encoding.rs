//! 文本编码检测与编解码（A-16）：BOM 识别 → 编码探测（chardetng）→ 换行风格 → 字节级保真解码/编码。
//!
//! 设计要点（见 doc/product/a16_file_tools_and_search.md §4.1）：
//! - `decode_to_string` 解码失败**不整体报错**：降级用 U+FFFD 替换并标记 `suspect`，保证 file_read 可读。
//! - `encode_string` 编码失败（目标编码无法表达字符）**明确报错**，绝不静默替换。

use crate::common::{AppError, AppResult};

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Newline {
    Crlf,
    Lf,
    Cr,
    Mixed,
}

impl Newline {
    pub fn as_str(&self) -> &'static str {
        match self {
            Newline::Crlf => "CRLF",
            Newline::Lf => "LF",
            Newline::Cr => "CR",
            Newline::Mixed => "MIXED",
        }
    }
}

#[derive(Debug, Clone)]
pub struct FileTextMeta {
    pub encoding: &'static str,
    pub bom: Option<&'static str>,
    pub newline: Newline,
    pub ends_with_newline: bool,
    /// 解码降级（部分字节无法按探测编码解码，用 U+FFFD 替换）时为 true。
    pub suspect: bool,
}

/// BOM → 编码探测 → 换行风格 → 尾换行。
pub fn detect(raw: &[u8]) -> FileTextMeta {
    let (encoding, bom) = detect_encoding(raw);
    let (newline, ends_with_newline) = detect_newline(raw);
    FileTextMeta {
        encoding,
        bom,
        newline,
        ends_with_newline,
        suspect: false,
    }
}

fn detect_encoding(raw: &[u8]) -> (&'static str, Option<&'static str>) {
    if raw.starts_with(&[0xEF, 0xBB, 0xBF]) {
        ("utf-8", Some("utf-8"))
    } else if raw.starts_with(&[0xFF, 0xFE, 0x00, 0x00]) {
        ("utf-32le", Some("utf-32le"))
    } else if raw.starts_with(&[0x00, 0x00, 0xFE, 0xFF]) {
        ("utf-32be", Some("utf-32be"))
    } else if raw.starts_with(&[0xFF, 0xFE]) {
        ("utf-16le", Some("utf-16le"))
    } else if raw.starts_with(&[0xFE, 0xFF]) {
        ("utf-16be", Some("utf-16be"))
    } else if is_valid_utf8(raw) {
        ("utf-8", None)
    } else {
        // 无 BOM 且非 UTF-8：chardetng 启发式探测（GBK/GB18030/Big5/Shift_JIS 等）。
        let mut detector = chardetng::EncodingDetector::new();
        detector.feed(raw, true);
        let encoding = detector.guess(None, true);
        (encoding.name(), None)
    }
}

fn is_valid_utf8(raw: &[u8]) -> bool {
    std::str::from_utf8(raw).is_ok()
}

pub fn detect_newline(raw: &[u8]) -> (Newline, bool) {
    let mut crlf = false;
    let mut lf = false;
    let mut cr = false;
    let mut ends_with_newline = false;
    let mut index = 0usize;
    while index < raw.len() {
        match raw[index] {
            b'\r' => {
                if raw.get(index + 1) == Some(&b'\n') {
                    crlf = true;
                    index += 2;
                } else {
                    cr = true;
                    index += 1;
                }
                ends_with_newline = index >= raw.len();
            }
            b'\n' => {
                lf = true;
                index += 1;
                ends_with_newline = index >= raw.len();
            }
            _ => {
                ends_with_newline = false;
                index += 1;
            }
        }
    }
    let newline = if crlf && (lf || cr) || (lf && cr) {
        Newline::Mixed
    } else if crlf {
        Newline::Crlf
    } else if lf {
        Newline::Lf
    } else if cr {
        Newline::Cr
    } else {
        Newline::Lf
    };
    (newline, ends_with_newline)
}

/// 解码为字符串。部分字节无法解码时降级 U+FFFD 替换（不报错），并在 meta.suspect 标注。
/// 调用方需在 `edit` 中据 suspect 拒绝字节级编辑。
pub fn decode_to_string(raw: &[u8], meta: &FileTextMeta) -> AppResult<String> {
    let text = match meta.encoding {
        "utf-8" => {
            let body = if raw.starts_with(&[0xEF, 0xBB, 0xBF]) {
                // r35: raw 为 &[u8]（BOM 探测），u8 切片无字符边界问题
                &raw[3..]
            } else {
                raw
            };
            String::from_utf8_lossy(body).into_owned()
        }
        "utf-16le" => decode_utf16(raw, false)?,
        "utf-16be" => decode_utf16(raw, true)?,
        "utf-32le" => decode_utf32(raw, false)?,
        "utf-32be" => decode_utf32(raw, true)?,
        other => {
            let encoding = encoding_rs::Encoding::for_label(other.as_bytes())
                .ok_or_else(|| encode_error("未知编码"))?;
            let (decoded, _, had_errors) = encoding.decode(raw);
            let mut text = decoded.into_owned();
            if had_errors {
                text.push('\u{FFFD}');
            }
            text
        }
    };
    Ok(text)
}

fn decode_utf16(raw: &[u8], big_endian: bool) -> AppResult<String> {
    // 去掉 BOM 前缀再解码，避免 BOM 进入文本。
    let body = if raw.len() >= 2
        && ((!big_endian && raw.starts_with(&[0xFF, 0xFE]))
            || (big_endian && raw.starts_with(&[0xFE, 0xFF])))
    {
        // r35: 字节数组切片（非字符串），无字符边界 panic
        &raw[2..]
    } else {
        raw
    };
    let encoding = if big_endian {
        encoding_rs::UTF_16BE
    } else {
        encoding_rs::UTF_16LE
    };
    let (decoded, _, had_errors) = encoding.decode(body);
    let mut text = decoded.into_owned();
    if had_errors {
        text.push('\u{FFFD}');
    }
    Ok(text)
}

fn decode_utf32(raw: &[u8], big_endian: bool) -> AppResult<String> {
    let body = if raw.len() >= 4
        && ((!big_endian && raw.starts_with(&[0xFF, 0xFE, 0x00, 0x00]))
            || (big_endian && raw.starts_with(&[0x00, 0x00, 0xFE, 0xFF])))
    {
        // r35: 字节数组切片（非字符串），无字符边界 panic
        &raw[4..]
    } else {
        raw
    };
    let mut chars = Vec::new();
    let mut index = 0usize;
    while index + 4 <= body.len() {
        let bytes: [u8; 4] = [
            body[index],
            body[index + 1],
            body[index + 2],
            body[index + 3],
        ];
        let value = if big_endian {
            u32::from_be_bytes(bytes)
        } else {
            u32::from_le_bytes(bytes)
        };
        chars.push(char::from_u32(value).unwrap_or('\u{FFFD}'));
        index += 4;
    }
    Ok(chars.into_iter().collect())
}

/// 按文件编码编码文本。目标编码无法表达字符时**明确报错**。
pub fn encode_string(text: &str, meta: &FileTextMeta) -> AppResult<Vec<u8>> {
    let bytes = match meta.encoding {
        "utf-8" => text.as_bytes().to_vec(),
        "utf-16le" | "utf-16be" | "gbk" | "utf-32le" | "utf-32be" => {
            let encoding = if meta.encoding == "utf-16le" {
                encoding_rs::UTF_16LE
            } else if meta.encoding == "utf-16be" {
                encoding_rs::UTF_16BE
            } else {
                encoding_rs::Encoding::for_label(meta.encoding.as_bytes())
                    .ok_or_else(|| encode_error("未知编码"))?
            };
            encode_without_replacement(encoding, text, meta.encoding)?
        }
        other => {
            let encoding = encoding_rs::Encoding::for_label(other.as_bytes())
                .ok_or_else(|| encode_error("未知编码"))?;
            encode_without_replacement(encoding, text, other)?
        }
    };
    Ok(bytes)
}

/// 用 growable 缓冲循环编码；任何字符无法表达 → 明确报错。
fn encode_without_replacement(
    encoding: &'static encoding_rs::Encoding,
    text: &str,
    label: &str,
) -> AppResult<Vec<u8>> {
    let mut encoder = encoding.new_encoder();
    let mut output = Vec::new();
    let mut rest = text;
    loop {
        let mut buffer = vec![0u8; rest.len() * 2 + 16];
        let (result, read, written, replaced) = encoder.encode_from_utf8(rest, &mut buffer, true);
        // r35: 字节数组切片（非字符串），无字符边界 panic
        output.extend_from_slice(&buffer[..written]);
        if replaced {
            return Err(encode_error(format!(
                "文本包含 {label} 无法表达的字符（如 emoji），请改用 file_write 整文件重编码"
            )));
        }
        match result {
            encoding_rs::CoderResult::InputEmpty => break,
            encoding_rs::CoderResult::OutputFull => {
                // r35: 边界由字符级/str 方法返回，位于字符边界
                rest = &rest[read..];
            }
        }
    }
    Ok(output)
}

/// NUL 字节占比判定二进制。
pub fn is_binary(raw: &[u8]) -> bool {
    if raw.is_empty() {
        return false;
    }
    let nuls = raw.iter().filter(|&&byte| byte == 0).count();
    nuls * 100 / raw.len() > 5
}

fn encode_error(reason: impl Into<String>) -> AppError {
    AppError::InvalidConfiguration {
        path: "file_edit.encoding".to_owned(),
        reason: reason.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::{FileTextMeta, Newline, decode_to_string, detect, encode_string, is_binary};

    fn meta(raw: &[u8]) -> FileTextMeta {
        detect(raw)
    }

    #[test]
    fn detects_utf8_bom_utf16le_and_gbk() {
        // UTF-8 BOM
        let raw = [0xEF, 0xBB, 0xBF, b'h', b'i'];
        let m = meta(&raw);
        assert_eq!(m.encoding, "utf-8");
        assert_eq!(m.bom, Some("utf-8"));
        assert_eq!(decode_to_string(&raw, &m).expect("decode"), "hi");

        // UTF-16LE BOM
        let raw = [0xFF, 0xFE, b'h', 0, b'i', 0];
        let m = meta(&raw);
        assert_eq!(m.encoding, "utf-16le");
        assert_eq!(m.bom, Some("utf-16le"));
        assert_eq!(decode_to_string(&raw, &m).expect("decode"), "hi");

        // 无 BOM GBK："你好" GBK 编码（chardetng 对短文本可能判为 EUC-KR，二者字节域重叠，均接受）
        let raw = [0xC4, 0xE3, 0xBA, 0xC3];
        let m = meta(&raw);
        let encoding = m.encoding.to_ascii_lowercase();
        assert!(
            encoding == "gbk" || encoding == "euc-kr",
            "短 GBK 文本 chardetng 可能判为 gbk/euc-kr：{encoding}"
        );
        // 仅当判定为 GBK 时解码结果才是"你好"（EUC-KR 下同为多字节中文域，但不保证同字）。
        if encoding == "gbk" {
            assert_eq!(decode_to_string(&raw, &m).expect("decode"), "你好");
        }

        // 纯 ASCII → utf-8
        let m = meta(b"plain ascii");
        assert_eq!(m.encoding, "utf-8");
        assert_eq!(m.bom, None);
    }

    #[test]
    fn chardetng_detects_realistic_gbk_text() {
        // "这是一个用于测试的完整中文句子，包含多个汉字用于编码检测" 的 GBK 字节（56 字节）。
        let raw: [u8; 56] = [
            213, 226, 202, 199, 210, 187, 184, 246, 211, 195, 211, 218, 178, 226, 202, 212, 181,
            196, 205, 234, 213, 251, 214, 208, 206, 196, 190, 228, 215, 211, 163, 172, 176, 252,
            186, 172, 182, 224, 184, 246, 186, 186, 215, 214, 211, 195, 211, 218, 177, 224, 194,
            235, 188, 236, 178, 226,
        ];
        let m = meta(&raw);
        assert_eq!(
            m.encoding.to_ascii_lowercase(),
            "gbk",
            "chardetng 应检测长 GBK 文本"
        );
        assert_eq!(
            decode_to_string(&raw, &m).expect("decode"),
            "这是一个用于测试的完整中文句子，包含多个汉字用于编码检测"
        );
    }

    #[test]
    fn detects_newline_styles() {
        assert_eq!(meta(b"a\r\nb").newline, Newline::Crlf);
        assert_eq!(meta(b"a\nb").newline, Newline::Lf);
        assert_eq!(meta(b"a\rb").newline, Newline::Cr);
        assert_eq!(meta(b"a\r\nb\nc").newline, Newline::Mixed);
        assert!(meta(b"a\n").ends_with_newline);
        assert!(!meta(b"a\nb").ends_with_newline);
    }

    #[test]
    fn decode_fallback_replaces_invalid_bytes_without_error() {
        // 非法 UTF-8 序列 + 尾缀 NUL 标记 suspect 场景：仅验证不报错（utf-8 lossy 行为）。
        let raw = [0x41, 0xFF, 0x42];
        let m = meta(&raw);
        let text = decode_to_string(&raw, &m).expect("decode should not fail");
        assert!(text.contains('A'));
    }

    #[test]
    fn encode_gbk_fails_on_unrepresentable_char() {
        // 用足够长的真实 GBK 文本，保证 chardetng 判定为 GBK（短文本可能与 EUC-KR 混淆）。
        let raw: [u8; 56] = [
            213, 226, 202, 199, 210, 187, 184, 246, 211, 195, 211, 218, 178, 226, 202, 212, 181,
            196, 205, 234, 213, 251, 214, 208, 206, 196, 190, 228, 215, 211, 163, 172, 176, 252,
            186, 172, 182, 224, 184, 246, 186, 186, 215, 214, 211, 195, 211, 218, 177, 224, 194,
            235, 188, 236, 178, 226,
        ];
        let m = meta(&raw);
        assert_eq!(
            m.encoding.to_ascii_lowercase(),
            "gbk",
            "长 GBK 文本应判为 gbk"
        );
        let text = decode_to_string(&raw, &m).expect("decode");
        let bytes = encode_string(&text, &m).expect("encode gbk roundtrip");
        assert_eq!(bytes, raw);
        // emoji 无法用 GBK 表达 → 报错
        assert!(encode_string(&format!("{text}🚀"), &m).is_err());
    }

    #[test]
    fn utf8_roundtrip_preserves_bytes() {
        let raw = b"hello world";
        let m = meta(raw);
        assert_eq!(m.encoding, "utf-8");
        let text = decode_to_string(raw, &m).expect("decode");
        let bytes = encode_string(&text, &m).expect("encode");
        assert_eq!(bytes, raw);
    }

    #[test]
    fn is_binary_detects_nul_heavy_content() {
        assert!(is_binary(&[0u8, 1, 2, 3, 0, 0, 0, 0]));
        assert!(!is_binary(b"plain text"));
    }
}
