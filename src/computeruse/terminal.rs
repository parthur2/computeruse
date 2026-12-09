use std::{io::Read, path::Path};

use portable_pty::{CommandBuilder, NativePtySystem, PtySize, PtySystem};

use crate::common::{AppError, AppResult};

pub fn run_controlled_command(
    root: &Path,
    program: &str,
    arguments: &[String],
) -> AppResult<String> {
    let pty_system = NativePtySystem::default();
    let pair = pty_system
        .openpty(PtySize {
            rows: 24,
            cols: 120,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|error| AppError::Filesystem(error.to_string()))?;
    let mut command = CommandBuilder::new(program);
    command.args(arguments);
    command.cwd(root);
    let mut child = pair
        .slave
        .spawn_command(command)
        .map_err(|error| AppError::Filesystem(error.to_string()))?;
    drop(pair.slave);
    let mut reader = pair
        .master
        .try_clone_reader()
        .map_err(|error| AppError::Filesystem(error.to_string()))?;
    drop(pair.master);
    let _status = child
        .wait()
        .map_err(|error| AppError::Filesystem(error.to_string()))?;
    let mut buf = Vec::new();
    reader.read_to_end(&mut buf).map_err(io_error)?;
    Ok(decode_command_output(&buf))
}

/// 命令输出编码检测与解码（Windows 下 cmd.exe 默认 GBK，Linux/macOS 通常 UTF-8）。
///
/// 三级降级策略：UTF-8 → GBK → chardetng 自动探测。
/// 用于所有外部命令输出（exec/git diff/git show 等）的统一编码处理。
///
/// A-41 E4：返回 (解码文本, 检出的编码标注)。exec/l_proc_* 结果头部附
/// `[encoding: utf-8|gbk|auto-detect]`，便于模型与用户识别潜在乱码风险。
pub fn decode_command_output(raw: &[u8]) -> String {
    decode_command_output_tagged(raw).0
}

/// A-41 E4：带编码标注的解码。返回 `(文本, 编码名)`。
pub fn decode_command_output_tagged(raw: &[u8]) -> (String, &'static str) {
    // 一级：严格 UTF-8（无 BOM 也尝试，大部分场景）
    if let Ok(s) = std::str::from_utf8(raw) {
        return (s.to_owned(), "utf-8");
    }
    // 二级：GBK/GB2312（Windows 中文环境常见）
    let (decoded, _, had_errors) = encoding_rs::GBK.decode(raw);
    if !had_errors {
        return (decoded.into_owned(), "gbk");
    }
    // 三级：chardetng 自动探测；仍失败时 U+FFFD 替换降级保证不 panic
    let mut detector = chardetng::EncodingDetector::new();
    detector.feed(raw, true);
    let encoding = detector.guess(None, true);
    let (final_decoded, _, _) = encoding.decode(raw);
    (final_decoded.into_owned(), "auto-detect")
}

fn io_error(error: std::io::Error) -> AppError {
    AppError::Filesystem(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::run_controlled_command;

    #[test]
    fn runs_a_command_in_pty_without_allowlist() {
        let root = std::env::current_dir().expect("workspace root");
        let _output =
            run_controlled_command(&root, "git", &["--version".to_owned()]).expect("pty command");
    }
}
