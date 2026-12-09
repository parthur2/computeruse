//! A-34 多屏幕管理模块：屏幕枚举、坐标转换。

use crate::common::{AppError, AppResult};
use serde::{Deserialize, Serialize};

/// 屏幕信息
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DisplayInfo {
    /// **屏幕序号**（1-based，`1` 恒为**主屏**；这是给模型和 `cap_type=1` 用的那一维）
    #[serde(default)]
    pub no: usize,
    /// 屏幕 ID（显示器硬件 id，是个大整数；历史参数，不要和 [`Self::no`] 混）
    pub id: u32,
    /// 屏幕名称
    pub name: String,
    /// 位置 x
    pub x: i32,
    /// 位置 y
    pub y: i32,
    /// 宽度
    pub width: i32,
    /// 高度
    pub height: i32,
    /// 是否主屏幕
    pub is_primary: bool,
}

/// 列出所有屏幕：**主屏恒为 1 号**，其余按系统枚举顺序 2、3…
///
/// 为什么要造「序号」这一维：`DisplayInfo.id` 是显示器的硬件 id（实测形如
/// `1685731124`），模型既猜不出也记不住 —— 指望它拿硬件 id 去指某一块屏，结果一定是
/// 乱指。序号是给**模型**看的稳定编号，两者的换算只在 sidecar 内部做一次。
///
/// 🔴 主屏排到首位是**约定**，不是巧合：`screen_no` 缺省/取 `0` 都表示主屏
/// （`Screen::all()` 的返回顺序在不同驱动下不稳定，但「谁是一号」必须由我们定）。
pub fn list_screens() -> AppResult<Vec<DisplayInfo>> {
    use screenshots::Screen;

    let screens = Screen::all().map_err(|e| AppError::Storage(format!("获取屏幕列表失败: {e}")))?;

    let mut result: Vec<DisplayInfo> = screens
        .iter()
        .map(|s| DisplayInfo {
            no: 0,
            id: s.display_info.id,
            name: format!("Screen_{}", s.display_info.id),
            x: s.display_info.x,
            y: s.display_info.y,
            width: s.display_info.width as i32,
            height: s.display_info.height as i32,
            is_primary: s.display_info.is_primary,
        })
        .collect();

    number_screens(&mut result);
    Ok(result)
}

/// 就地编号：主屏挪到第 1 位，其余按现有顺序顺延。
fn number_screens(screens: &mut Vec<DisplayInfo>) {
    if let Some(pos) = screens.iter().position(|s| s.is_primary) {
        if pos != 0 {
            let primary = screens.remove(pos);
            screens.insert(0, primary);
        }
    }
    for (i, s) in screens.iter_mut().enumerate() {
        s.no = i + 1;
    }
}

/// 按**序号**取屏幕 id（`0` / 越界 ⇒ 主屏 / 报错）。
///
/// 返回 `id` 是为了让 `screen_capture::capture_screen_by_id` 不用改签名 ——
/// 那条函数内部的「`None | Some(0)` = 主屏」语义与这里一致。
pub fn id_of_screen_no(no: Option<u32>) -> AppResult<Option<u32>> {
    let screens = list_screens()?;
    if screens.is_empty() {
        return Err(AppError::Storage("未检测到任何屏幕".to_owned()));
    }
    match no.unwrap_or(0) {
        0 => Ok(screens.first().map(|s| s.id)),
        n => {
            let wanted = n as usize;
            screens
                .iter()
                .find(|s| s.no == wanted)
                .map(|s| s.id)
                .map(Some)
                .ok_or_else(|| {
                    AppError::Storage(format!(
                        "[invalid_screen_no] 屏幕序号 {wanted} 不存在 —— \
                         本机只有 {} 块屏（1..{}）。用 action=list_screens 看实际清单。",
                        screens.len(),
                        screens.len()
                    ))
                })
        }
    }
}

/// 获取主屏幕信息
pub fn get_primary_screen() -> AppResult<DisplayInfo> {
    let screens = list_screens()?;

    screens
        .into_iter()
        .find(|s| s.is_primary)
        .ok_or_else(|| AppError::Storage("未找到主屏幕".to_owned()))
}

/// 根据屏幕 ID 获取屏幕信息
pub fn get_screen_by_id(screen_id: u32) -> AppResult<DisplayInfo> {
    let screens = list_screens()?;

    screens
        .into_iter()
        .find(|s| s.id == screen_id)
        .ok_or_else(|| AppError::Storage(format!("未找到屏幕 ID: {screen_id}")))
}

/// 检查坐标是否在指定屏幕范围内
pub fn is_point_on_screen(x: i32, y: i32, screen_id: Option<u32>) -> AppResult<bool> {
    let screen = match screen_id {
        Some(id) => get_screen_by_id(id)?,
        None => get_primary_screen()?,
    };

    Ok(x >= screen.x
        && x < screen.x + screen.width
        && y >= screen.y
        && y < screen.y + screen.height)
}

/// 将局部坐标转换为全局坐标
pub fn local_to_global(x: i32, y: i32, screen_id: u32) -> AppResult<(i32, i32)> {
    let screen = get_screen_by_id(screen_id)?;
    Ok((screen.x + x, screen.y + y))
}

/// 将全局坐标转换为局部坐标（返回屏幕 ID 和局部坐标）
pub fn global_to_local(x: i32, y: i32) -> AppResult<(u32, i32, i32)> {
    let screens = list_screens()?;

    for screen in &screens {
        if x >= screen.x
            && x < screen.x + screen.width
            && y >= screen.y
            && y < screen.y + screen.height
        {
            return Ok((screen.id, x - screen.x, y - screen.y));
        }
    }

    Err(AppError::Storage(format!(
        "坐标 ({x}, {y}) 不在任何屏幕范围内"
    )))
}

/// 获取包含指定坐标的屏幕
pub fn find_screen_by_point(x: i32, y: i32) -> AppResult<Option<DisplayInfo>> {
    let screens = list_screens()?;

    for screen in &screens {
        if x >= screen.x
            && x < screen.x + screen.width
            && y >= screen.y
            && y < screen.y + screen.height
        {
            return Ok(Some(screen.clone()));
        }
    }

    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_list_screens() {
        let result = list_screens();
        assert!(result.is_ok());
        let screens = result.unwrap();
        println!("检测到 {} 个屏幕", screens.len());
        for s in &screens {
            println!(
                "  屏幕 {}: {} ({}x{}, primary={})",
                s.id, s.name, s.width, s.height, s.is_primary
            );
        }
    }

    #[test]
    fn test_get_primary_screen() {
        let result = get_primary_screen();
        if let Ok(screen) = result {
            assert!(screen.is_primary);
            println!(
                "主屏幕: {} ({}x{})",
                screen.name, screen.width, screen.height
            );
        }
    }

    #[test]
    fn test_coordinate_conversion() {
        // 测试坐标转换
        let screens = list_screens().unwrap_or_default();
        if !screens.is_empty() {
            let screen = &screens[0];
            let (gx, gy) = local_to_global(100, 100, screen.id).unwrap();
            assert_eq!(gx, screen.x + 100);
            assert_eq!(gy, screen.y + 100);
        }
    }
}
