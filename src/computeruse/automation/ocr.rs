//! OCR 动作分派：取图（本地图片直读 / 截屏取证）→ 交给进程内 OCR 引擎 → 映射响应。
//! 三个出口是 find（找首个命中）、find_all（全部文本块）、ocr_table（按版式抽表格）。

use super::*;
use crate::common::AppError;

impl DesktopAutomation {
    /// `find`：在图中找第一处包含 `target` 的文本块（带角点坐标 + 全量文本）。
    pub(super) fn handle_find(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let target = request.target.as_deref().map(str::trim).filter(|v| !v.is_empty());
        let Some(target) = target else {
            return Err(AppError::Storage(
                "[ocr_missing_target] action=find 需要 target（要找的文字）。\
                 只想拿到全部文字就改用 action=find_all，它不需要 target。"
                    .to_owned(),
            ));
        };
        let (path, temp) = Self::image_of(request)?;
        let outcome = super::super::ocr_adapter::find_text_in_image(&path, target);
        Self::drop_temp(temp);
        Ok(DesktopResponse {
            success: true,
            data: Some(serde_json::to_value(outcome?).unwrap_or_default()),
            error: None,
        })
    }

    /// `find_all`：返回图中全部文本块（text + 中心点 + 角点 + 置信度）。
    pub(super) fn handle_find_all(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let (path, temp) = Self::image_of(request)?;
        let outcome = super::super::ocr_adapter::recognize_all_text(&path);
        Self::drop_temp(temp);
        let blocks = outcome?;
        Ok(DesktopResponse {
            success: true,
            data: Some(serde_json::json!({
                "count": blocks.len(),
                "blocks": blocks,
            })),
            error: None,
        })
    }

    /// `ocr_table`：按版式把表格抽成行记录 + Markdown。
    pub(super) fn handle_ocr_table(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let (path, temp) = Self::image_of(request)?;
        let outcome = super::super::ocr_adapter::extract_table(
            &path,
            request.profile.as_deref(),
            request.scales.as_deref(),
            request.thorough.unwrap_or(true),
        );
        Self::drop_temp(temp);
        Ok(DesktopResponse {
            success: true,
            data: Some(outcome?),
            error: None,
        })
    }

    /// 本次要识别的图片：给了 `image_path` 就直接用，否则截屏取证落成临时 PNG。
    ///
    /// 返回 `(绝对路径, 需要清理的临时文件)` —— 临时文件由调用方在**用完或失败后**都删掉，
    /// 所以这里把「清理」和「识别」分开返回，而不是在内部 try/finally。
    fn image_of(request: &DesktopRequest) -> AppResult<(String, Option<std::path::PathBuf>)> {
        let given = request
            .image_path
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        if let Some(raw) = given {
            let absolute = Self::absolute_image(raw, request.project_root.as_deref());
            if !absolute.is_file() {
                return Err(AppError::Storage(format!(
                    "[ocr_image_not_found] 图像文件不存在：{}。\
                     相对路径按项目根解析；也可以先 computer_capture 落盘拿到路径再传这里。",
                    absolute.display()
                )));
            }
            return Ok((absolute.to_string_lossy().into_owned(), None));
        }
        let temp = Self::capture_to_temp(request.screen_id, request.hwnd)?;
        Ok((temp.to_string_lossy().into_owned(), Some(temp)))
    }

    /// 相对路径按项目根解析；没有项目根就交给子进程的 cwd（与历史行为一致）。
    fn absolute_image(raw: &str, project_root: Option<&str>) -> std::path::PathBuf {
        let path = std::path::PathBuf::from(raw);
        if path.is_absolute() {
            return path;
        }
        match project_root.map(str::trim).filter(|root| !root.is_empty()) {
            Some(root) => std::path::Path::new(root).join(path),
            None => path,
        }
    }

    fn drop_temp(temp: Option<std::path::PathBuf>) {
        if let Some(path) = temp {
            let _ = std::fs::remove_file(path);
        }
    }
}