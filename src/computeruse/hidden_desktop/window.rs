use super::*;

// ─── 桌面上的一张窗口 ───────────────────────────────────────────

/// 隐藏桌面上的一个窗口（枚举结果）。
#[derive(Debug, Clone, Serialize)]
pub struct DesktopWindow {
    /// 窗口句柄
    pub hwnd: i64,
    /// 窗口标题
    pub title: String,
    /// 窗口类名
    pub class_name: String,
    /// 左上 x
    pub x: i32,
    /// 左上 y
    pub y: i32,
    /// 宽
    pub width: i32,
    /// 高
    pub height: i32,
    /// 是否可见
    pub visible: bool,
    /// 所属进程 id
    pub pid: u32,
}

impl DesktopWindow {
    /// 面积（供"挑最大的可见窗口"用）。
    pub fn area(&self) -> i64 {
        (self.width.max(0) as i64) * (self.height.max(0) as i64)
    }

    /// 是否"看起来是被测程序的主窗口"：可见且面积够大。
    ///
    /// 隐藏桌面上会自动出现 `UAC Input Indicator` / `CiceroUIWndFrame` /
    /// `MSCTFIME UI` 等系统窗口（方案 §12.4 实测），必须按可见 + 面积筛掉。
    pub fn is_plausible_main(&self) -> bool {
        self.visible && self.area() >= MIN_INTERESTING_AREA
    }

    /// 点是否落在窗口矩形内。
    pub fn contains_point(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }
}
