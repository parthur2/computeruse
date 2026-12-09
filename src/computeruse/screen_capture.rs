//! A-34 屏幕截图模块：使用 screenshots crate 实现跨平台截图。
//! 支持主屏幕截图、指定屏幕截图、指定区域截图、指定窗口截图。

use crate::common::{AppError, AppResult};
use base64::Engine;

/// 截图结果
#[derive(Debug, Clone, serde::Serialize)]
pub struct ScreenshotResult {
    /// 图片格式（固定为 png）
    pub format: String,
    /// Base64 编码的图片数据
    pub base64: String,
    /// 图片宽度
    pub width: u32,
    /// 图片高度
    pub height: u32,
    /// **取帧通道**：`cdp` / `print_window` / `screen_crop` / `screen` / `screen_region`
    ///
    /// 为什么要暴露给模型：它是"这张图能不能信"的关键线索。
    /// - `cdp` / `print_window`：按窗口取渲染内容，不碰屏幕 —— 可信
    /// - `screen_crop` / `screen` / `screen_region`：先截屏再裁 —— 用户窗口可能盖在上面，
    ///   且被测窗口不在任何显示器上时截到的是**用户自己的画面**
    pub channel: String,
}

/// 截取主屏幕
pub fn capture_primary_screen() -> AppResult<ScreenshotResult> {
    capture_screen_by_id(None)
}

/// 截取指定屏幕
///
/// 🔴 首行是自身防护闸：整屏读取属于「读自己的屏幕」，`all` 模式下直接拒绝。
pub fn capture_screen_by_id(screen_id: Option<u32>) -> AppResult<ScreenshotResult> {
    use screenshots::Screen;

    super::self_guard::guard_full_screen("屏幕截图")?;

    let screens = Screen::all().map_err(|e| AppError::Storage(format!("获取屏幕列表失败: {e}")))?;

    if screens.is_empty() {
        return Err(AppError::Storage("未检测到任何屏幕".to_owned()));
    }

    let screen = if matches!(screen_id, None | Some(0)) {
        // A-61 修复：None 或 Some(0) 都表示主屏（兼容 LLM 常见的 0=主屏 语义，
        // 实际屏幕 ID 是硬件大整数，如 1685731124）
        let mut iter = screens.into_iter();
        iter.find(|s| s.display_info.is_primary)
            .or_else(|| iter.next())
    } else {
        let id = screen_id.expect("非 0/None 已在上方分支排除");
        screens.into_iter().find(|s| s.display_info.id == id)
    }
    .ok_or_else(|| AppError::Storage("未找到目标屏幕".to_owned()))?;

    let image = screen
        .capture()
        .map_err(|e| AppError::Storage(format!("截图失败: {e}")))?;

    // 将 ImageBuffer 转换为 PNG 字节
    let png_data = image_to_png_bytes(&image)?;

    let width = image.width();
    let height = image.height();

    Ok(ScreenshotResult {
        format: "png".to_owned(),
        base64: base64::engine::general_purpose::STANDARD.encode(&png_data),
        width,
        height,
        channel: "screen".to_owned(),
    })
}

/// 按**屏幕序号**截取整屏（`0` / 省略 = 主屏，`list_screens` 的 `no`）。
///
/// 为什么要有这一层：`capture_screen_by_id` 吃的是显示器**硬件 id**（形如
/// `1685731124`），模型既猜不出也记不住 —— 给模型看的编号必须是 1/2/3 这种。
pub fn capture_screen_by_no(screen_no: Option<u32>) -> AppResult<ScreenshotResult> {
    let id = super::display_manager::id_of_screen_no(screen_no)?;
    capture_screen_by_id(id)
}

/// 截取屏幕的一个矩形区域：**坐标是虚拟桌面坐标**（多屏时副屏可以为负、可以跨屏原点）。
///
/// `x`,`y` = 左上角；`x1`,`y1` = 右下角。`screen_no` 省略时按左上角落在哪块屏判定
/// （不在任何屏内 ⇒ 主屏）。
pub fn capture_rect(
    screen_no: Option<u32>,
    x: i32,
    y: i32,
    x1: i32,
    y1: i32,
) -> AppResult<ScreenshotResult> {
    let width = x1 - x;
    let height = y1 - y;
    if width <= 0 || height <= 0 {
        return Err(AppError::Storage(format!(
            "[invalid_region] 右下角必须在左下方/右上方之外：({x},{y})→({x1},{y1}) 得 {width}x{height}。\
             `x`,`y` 是左上角、`x1`,`y1` 是右下角，都是**虚拟桌面绝对坐标**\
             （副屏在主屏左边时 x 可以为负）；想换次序就先把两个数对调。"
        )));
    }
    capture_region_on(screen_no, x, y, width, height)
}

/// 截取指定区域
///
/// 旧入口：不带屏幕选择。历史实现恒取 `screens[0]`（**不一定是主屏**，多屏时
/// 经常截错那一块），现在按 `screen_no` / 左上角所在屏判定。
pub fn capture_region(x: i32, y: i32, width: i32, height: i32) -> AppResult<ScreenshotResult> {
    capture_region_on(None, x, y, width, height)
}

/// 截：`x`,`y`,`width`,`height` 为虚拟桌面绝对坐标，`screen_no` 可指定落在哪块屏。
///
/// 🔴 首行是自身防护闸：区域读取同样属于屏幕级读取，`all` 模式下直接拒绝。
pub fn capture_region_on(
    screen_no: Option<u32>,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) -> AppResult<ScreenshotResult> {
    use screenshots::Screen;

    super::self_guard::guard_full_screen("区域截图")?;

    let screens = Screen::all().map_err(|e| AppError::Storage(format!("获取屏幕列表失败: {e}")))?;
    // 🔴 跨屏矩形：窗口横跨两块屏时（实测豆包窗口横跨副屏 `x=3840` 与 `x=1920`
    //    两块的交界），只按「左上角所在那块屏」裁 ⇒ 超出那块的部分**裁出来是空白**。
    //    ⇒ 先把矩形按屏切开，逐屏裁剪，再拼回一张画布。
    let pieces = split_rect_across_screens(&screens, x, y, width, height);
    if pieces.len() > 1 {
        return capture_rect_across_screens(&screens, &pieces, width, height);
    }
    let index = region_screen_index(&screens, screen_no, x, y)?;
    let screen = &screens[index];

    // 虚拟桌面坐标 → 该屏自己的坐标系（多屏时左上角不一定是 (0,0)）
    let origin_x = screen.display_info.x;
    let origin_y = screen.display_info.y;

    let full_image = screen
        .capture()
        .map_err(|e| AppError::Storage(format!("截图失败: {e}")))?;

    let cropped = crop_image(&full_image, x - origin_x, y - origin_y, width, height)?;
    let png_data = image_to_png_bytes(&cropped)?;

    Ok(ScreenshotResult {
        format: "png".to_owned(),
        base64: base64::engine::general_purpose::STANDARD.encode(&png_data),
        width: cropped.width(),
        height: cropped.height(),
        channel: "screen_region".to_owned(),
    })
}

/// 一块屏上要裁的那一片。
///
/// 字段：屏下标 / 屏内 x / 屏内 y / 宽 / 高 / 画布 x / 画布 y。
type ScreenPiece = (usize, i32, i32, i32, i32, i32, i32);

/// 把虚拟桌面矩形按屏切开，返回每块屏上的交集。
fn split_rect_across_screens(
    screens: &[screenshots::Screen],
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) -> Vec<ScreenPiece> {
    let rects: Vec<(i32, i32, i32, i32)> = screens
        .iter()
        .map(|s| {
            (
                s.display_info.x,
                s.display_info.y,
                s.display_info.width as i32,
                s.display_info.height as i32,
            )
        })
        .collect();
    split_rect_by_screen_rects(&rects, x, y, width, height)
}

/// 纯计算版：按屏矩形切开（**不碰系统** ⇒ 可单测）。
///
/// 返回：屏下标 / 屏内 x / 屏内 y / 宽 / 高 / 画布 x / 画布 y。
fn split_rect_by_screen_rects(
    screen_rects: &[(i32, i32, i32, i32)],
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) -> Vec<ScreenPiece> {
    let right = x + width;
    let bottom = y + height;
    let mut out = Vec::new();
    for (index, (sx, sy, sw, sh)) in screen_rects.iter().copied().enumerate() {
        let left = x.max(sx);
        let top = y.max(sy);
        let piece_right = right.min(sx + sw);
        let piece_bottom = bottom.min(sy + sh);
        if piece_right <= left || piece_bottom <= top {
            continue;
        }
        out.push((
            index,
            left - sx,
            top - sy,
            piece_right - left,
            piece_bottom - top,
            left - x,
            top - y,
        ));
    }
    out
}

/// 逐屏裁剪并拼成一张画布（跨屏矩形的正解）。
fn capture_rect_across_screens(
    screens: &[screenshots::Screen],
    pieces: &[ScreenPiece],
    width: i32,
    height: i32,
) -> AppResult<ScreenshotResult> {
    use screenshots::image::{ImageBuffer, Rgba};

    let mut canvas = ImageBuffer::<Rgba<u8>, Vec<u8>>::new(width as u32, height as u32);
    for (index, in_x, in_y, w, h, canvas_x, canvas_y) in pieces.iter().copied() {
        let full = screens[index]
            .capture()
            .map_err(|e| AppError::Storage(format!("截图失败: {e}")))?;
        let piece = crop_image(&full, in_x, in_y, w, h)?;
        screenshots::image::imageops::replace(
            &mut canvas,
            &piece,
            canvas_x as i64,
            canvas_y as i64,
        );
    }
    let png_data = image_to_png_bytes(&canvas)?;
    Ok(ScreenshotResult {
        format: "png".to_owned(),
        base64: base64::engine::general_purpose::STANDARD.encode(&png_data),
        width: canvas.width(),
        height: canvas.height(),
        channel: "screen_region".to_owned(),
    })
}

/// 这块区域该在哪块屏上截。
fn region_screen_index(
    screens: &[screenshots::Screen],
    screen_no: Option<u32>,
    x: i32,
    y: i32,
) -> AppResult<usize> {
    if screens.is_empty() {
        return Err(AppError::Storage("未检测到任何屏幕".to_owned()));
    }
    if let Some(no) = screen_no {
        if no > 0 {
            let id = super::display_manager::id_of_screen_no(Some(no))?
                .ok_or_else(|| AppError::Storage("未找到目标屏幕".to_owned()))?;
            return screens
                .iter()
                .position(|s| s.display_info.id == id)
                .ok_or_else(|| AppError::Storage("未找到目标屏幕".to_owned()));
        }
    }
    // 没指定：点在谁的矩形里就算谁的 —— 否则退回主屏（**不是** index 0）
    screens
        .iter()
        .position(|s| screen_contains(s, x, y))
        .or_else(|| screens.iter().position(|s| s.display_info.is_primary))
        .or(Some(0))
        .ok_or_else(|| AppError::Storage("未找到目标屏幕".to_owned()))
}

/// 窗口取帧的**统一入口**（所有"抓某个窗口"的调用点都该走这里，方案 §6.5）。
///
/// 按被测引擎走不同通道 —— 这不是优化，是**正确性**要求：
///
/// | 窗口类型 | 通道 | 为什么必须用这条 |
/// |---|---|---|
/// | Chromium / WebView2（窗口类名 `Chrome_*`）且调试端口可达 | CDP `Page.captureScreenshot` | 从浏览器合成器取帧，不经 OS/DWM；`PrintWindow` 对它只拿得到背景层 |
/// | 原生 Win32（WinForms / WPF / MFC / 经典控件） | `PrintWindow(PW_RENDERFULLCONTENT)` | 按窗口取渲染内容，不截全屏 |
/// | 上面两条都失败 | 屏幕裁剪（旧实现，兜底） | ⚠️ 会截到盖在上面的用户窗口，只是"总比什么都没有好" |
///
/// 🔴 旧实现在这里是**先截全屏再裁剪**，所以用户窗口盖上来就截成用户的窗口 ——
/// 那既是取证错误，也是**把用户屏幕内容混进测试产物**的隐私问题。新实现在
/// 前两条通道上都不碰屏幕。
/// 🔴 口径（2026-11-14 修订）：**只读观测放行** —— 截图是"看"，不是"动"，
/// 受保护进程的窗口照样可以取帧（模型要能看见自己的界面才能判断界面长什么样）。
pub fn capture_for_window(hwnd: u64) -> AppResult<ScreenshotResult> {
    // 通道 1：Chromium / WebView2 → CDP（唯一可信路径）
    if window_is_chromium_family(hwnd) {
        let port = crate::computeruse::script_engine::DesktopAutomationConfig::from_system_config()
            .cdp_port;
        if crate::computeruse::cdp_dom::cdp_available(port) {
            match crate::computeruse::cdp_dom::capture_page(port) {
                Ok(shot) => return Ok(shot),
                Err(e) => eprintln!(
                    "[screen_capture] CDP 截图失败（hwnd={hwnd:#x}），退回屏幕裁剪：{e}"
                ),
            }
        } else {
            eprintln!(
                "[screen_capture] {hwnd:#x} 是 Chromium 系，但 CDP 端口 {port} 不可达 —— \
                 退回屏幕裁剪（⚠️ 会截到盖在窗口上的其它窗口）"
            );
        }
        // 🔴 Chromium 系**不能**走 PrintWindow：它只拿得到背景层（一片黑），
        // 模型据此会说「界面是空的 / 找不到那句话」—— 豆包、VSCode、Chrome 这类
        // 应用（Electron 宿主）都没开 CDP 端口，只能按屏幕上的实际画面取。
        return capture_window_by_screen_crop(hwnd);
    }
    capture_window(hwnd)
}

/// 抓单个窗口（优先 `PrintWindow`，失败再退回屏幕裁剪）。
///
/// 🔴 口径（2026-11-14 修订）：**只读观测放行** —— 截图不改变任何状态。
pub fn capture_window(hwnd: u64) -> AppResult<ScreenshotResult> {
    #[cfg(target_os = "windows")]
    {
        match print_window_png(hwnd) {
            Ok(shot) => return Ok(shot),
            Err(e) => eprintln!(
                "[screen_capture] PrintWindow 失败（hwnd={hwnd:#x}），\
                 退回屏幕裁剪 —— 注意这会截到盖在窗口上的其它窗口：{e}"
            ),
        }
    }
    capture_window_by_screen_crop(hwnd)
}

/// `PrintWindow(hwnd, hdc, PW_RENDERFULLCONTENT)` 取帧。
///
/// ⚠️ `PW_RENDERFULLCONTENT` 是能抓到 DirectComposition 内容的关键 flag，缺了它
/// 很多现代窗口只会得到一片空白。**但对 Chromium 系它依然不够**（只拿背景层），
/// 所以 Chromium 必须先走 [`capture_for_window`] 的 CDP 分支。
/// `GetDIBits` 取 32bpp 像素并做 BGRA→RGBA 翻转（Alpha 置满）；取不到返回空 Vec。
#[cfg(target_os = "windows")]
fn dib_to_rgba(
    hdc_mem: windows::Win32::Graphics::Gdi::HDC,
    hbm: windows::Win32::Graphics::Gdi::HBITMAP,
    w: i32,
    hh: i32,
) -> Vec<u8> {
    use windows::Win32::Graphics::Gdi::{
        BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, GetDIBits,
    };
    let mut bmi = BITMAPINFO::default();
    bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = w;
    // 负高度 = top-down，省掉一次行翻转
    bmi.bmiHeader.biHeight = -hh;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = 0; // BI_RGB
    bmi.bmiHeader.biSizeImage = (w * hh * 4) as u32;

    let mut raw = vec![0u8; (w * hh * 4) as usize];
    let lines = unsafe {
        GetDIBits(
            hdc_mem,
            hbm,
            0,
            hh as u32,
            Some(raw.as_mut_ptr() as *mut std::ffi::c_void),
            &mut bmi,
            DIB_RGB_COLORS,
        )
    };
    if lines == 0 {
        return Vec::new();
    }
    // DIB 32bpp 是 BGRA；PNG 要 RGBA。Alpha 一律置满 —— PrintWindow 不写 alpha，
    // 留着 0 会让整张图全透明。
    for px in raw.chunks_exact_mut(4) {
        px.swap(0, 2);
        px[3] = 255;
    }
    raw
}

/// `PrintWindow` + `GetDIBits`：在窗口上画一帧并取回像素；失败时按原样报错。
#[cfg(target_os = "windows")]
fn print_window_pixels(hwnd: u64, w: i32, hh: i32) -> AppResult<Vec<u8>> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetWindowDC, HGDIOBJ,
        SelectObject,
    };
    use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
    use windows::Win32::UI::WindowsAndMessaging::PW_RENDERFULLCONTENT;

    let h = HWND(hwnd as *mut std::ffi::c_void);
    // 整段 GDI 必须在同一个 unsafe 块里成对释放（中途 return 会漏 DC / 位图）。
    let mut buf: Vec<u8> = Vec::new();
    unsafe {
        let hdc_window = GetWindowDC(h);
        if hdc_window.is_invalid() {
            return Err(AppError::Storage("GetWindowDC 失败".to_owned()));
        }
        let hdc_mem = CreateCompatibleDC(hdc_window);
        let hbm = CreateCompatibleBitmap(hdc_window, w, hh);
        let old = SelectObject(hdc_mem, HGDIOBJ(hbm.0));

        let ok = PrintWindow(h, hdc_mem, PRINT_WINDOW_FLAGS(PW_RENDERFULLCONTENT)).as_bool();

        if ok {
            buf = dib_to_rgba(hdc_mem, hbm, w, hh);
        }

        SelectObject(hdc_mem, old);
        let _ = DeleteObject(HGDIOBJ(hbm.0));
        let _ = DeleteDC(hdc_mem);
        let _ = windows::Win32::Graphics::Gdi::ReleaseDC(h, hdc_window);

        if !ok {
            return Err(AppError::Storage(format!(
                "PrintWindow 返回失败（hwnd={hwnd:#x}）"
            )));
        }
    }
    Ok(buf)
}

#[cfg(target_os = "windows")]
fn print_window_png(hwnd: u64) -> AppResult<ScreenshotResult> {
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

    let h = HWND(hwnd as *mut std::ffi::c_void);
    let mut rect = RECT::default();
    unsafe { GetWindowRect(h, &mut rect) }
        .map_err(|e| AppError::Storage(format!("获取窗口位置失败 hwnd={hwnd:?}: {e}")))?;
    let (w, hh) = (rect.right - rect.left, rect.bottom - rect.top);
    if w <= 0 || hh <= 0 {
        return Err(AppError::Storage(
            "窗口尺寸无效（可能已最小化或隐藏）".to_owned(),
        ));
    }

    let buf = print_window_pixels(hwnd, w, hh)?;
    if buf.is_empty() {
        return Err(AppError::Storage(format!(
            "GetDIBits 未取到像素（hwnd={hwnd:#x}）"
        )));
    }
    let img =
        screenshots::image::ImageBuffer::from_raw(w as u32, hh as u32, buf).ok_or_else(|| {
            AppError::Storage("构造位图缓冲失败（尺寸与数据长度不匹配）".to_owned())
        })?;
    let png = image_to_png_bytes(&img)?;
    Ok(ScreenshotResult {
        format: "png".to_owned(),
        base64: base64::engine::general_purpose::STANDARD.encode(&png),
        width: w as u32,
        height: hh as u32,
        channel: "print_window".to_owned(),
    })
}

/// 窗口是不是 Chromium 家族（Chrome / Edge / WebView2 宿主）。
///
/// 判据是**窗口类名**：Chromium 把顶层窗口建成 `Chrome_WidgetWin_0/1`，
/// 渲染子窗口是 `Chrome_RenderWidgetHostHWND`。Tauri / Electron 的宿主窗口类名可能是
/// 自己的（如 `Tauri Window`），但 WebView2 子窗口仍是 `Chrome_*`，
/// 所以顶层和**全部后代**都要查（`EnumChildWindows` 本身就递归）。
pub fn window_is_chromium_family(hwnd: u64) -> bool {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{EnumChildWindows, GetClassNameW};

        unsafe extern "system" fn cb(w: HWND, lparam: LPARAM) -> BOOL {
            let found = &mut *(lparam.0 as *mut bool);
            let mut buf = [0u16; 256];
            let n = GetClassNameW(w, &mut buf).max(0) as usize;
            let cls = String::from_utf16_lossy(&buf[..n.min(buf.len())]);
            if cls.starts_with("Chrome_") || cls.starts_with("Chrome_WidgetWin") {
                *found = true;
                return BOOL(0); // 找到就停
            }
            BOOL(1)
        }

        let h = HWND(hwnd as *mut std::ffi::c_void);
        // 🔴 必须先校验句柄有效：`EnumChildWindows(NULL, ...)` 按文档**等价于 EnumWindows**，
        // 会把用户桌面上真实存在的 Chrome 窗口当成"目标窗口的子窗口"，于是对空句柄返回 true。
        if !unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindow(h) }.as_bool() {
            return false;
        }
        // 顶层自己的类名
        let mut top = [0u16; 256];
        let tn = unsafe { GetClassNameW(h, &mut top) }.max(0) as usize;
        let top_cls = String::from_utf16_lossy(&top[..tn.min(top.len())]);
        if top_cls.starts_with("Chrome_") {
            return true;
        }

        let mut found = false;
        let _ = unsafe { EnumChildWindows(h, Some(cb), LPARAM(&mut found as *mut bool as isize)) };
        found
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd;
        false
    }
}

/// 旧实现：**先截全屏再裁剪**。
///
/// ⚠️ 保留只为兜底。它的两个已知缺陷（也是本次改造的动机）：
/// 1. 用户窗口盖在被测窗口上时，截到的是**用户的窗口**；
/// 2. 窗口不在任何显示器上（隐藏桌面）时，裁出来的是屏幕对应位置的**用户画面**。
fn capture_window_by_screen_crop(hwnd: u64) -> AppResult<ScreenshotResult> {
    use screenshots::Screen;

    let (x, y, w, h) = window_screen_rect(hwnd)?;

    // 找到包含窗口中心点的屏幕（窗口可能位于副屏，坐标可为负）
    let screens = Screen::all().map_err(|e| AppError::Storage(format!("获取屏幕列表失败: {e}")))?;
    if screens.is_empty() {
        return Err(AppError::Storage("未检测到任何屏幕".to_owned()));
    }
    let (center_x, center_y) = (x + w / 2, y + h / 2);
    let screen = screens
        .iter()
        .find(|s| screen_contains(s, center_x, center_y))
        .or_else(|| screens.first())
        .ok_or_else(|| AppError::Storage("未找到窗口所在屏幕".to_owned()))?;

    let image = screen
        .capture()
        .map_err(|e| AppError::Storage(format!("截图失败: {e}")))?;

    // 窗口在该屏幕内的相对坐标裁剪
    let rel_x = x - screen.display_info.x;
    let rel_y = y - screen.display_info.y;
    let cropped = crop_image(&image, rel_x, rel_y, w, h)?;

    let png_data = image_to_png_bytes(&cropped)?;
    Ok(ScreenshotResult {
        format: "png".to_owned(),
        base64: base64::engine::general_purpose::STANDARD.encode(&png_data),
        width: cropped.width(),
        height: cropped.height(),
        channel: "screen_crop".to_owned(),
    })
}

/// 取窗口的屏幕矩形 (x, y, w, h) 并校验尺寸；非 Windows 直接报错。
fn window_screen_rect(hwnd: u64) -> AppResult<(i32, i32, i32, i32)> {
    // 获取窗口全局位置（Windows）
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Foundation::{HWND, RECT};
        use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
        let rect = unsafe {
            let hwnd = HWND(hwnd as *mut std::ffi::c_void);
            let mut rect = RECT::default();
            if GetWindowRect(hwnd, &mut rect).is_err() {
                return Err(AppError::Storage(format!("获取窗口位置失败 hwnd={hwnd:?}")));
            }
            rect
        };
        let (x, y, w, h) = (
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
        );
        if w <= 0 || h <= 0 {
            return Err(AppError::Storage(
                "窗口尺寸无效（可能已最小化或隐藏）".to_owned(),
            ));
        }
        Ok((x, y, w, h))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd;
        Err(AppError::Storage("窗口截图仅支持 Windows".to_owned()))
    }
}

/// 屏幕矩形是否包含点 (cx, cy)。
fn screen_contains(s: &screenshots::Screen, cx: i32, cy: i32) -> bool {
    let sx = s.display_info.x;
    let sy = s.display_info.y;
    let sw = s.display_info.width as i32;
    let sh = s.display_info.height as i32;
    cx >= sx && cx < sx + sw && cy >= sy && cy < sy + sh
}

/// 列出所有可用屏幕
pub fn list_screens() -> AppResult<Vec<ScreenInfo>> {
    use screenshots::Screen;

    let screens = Screen::all().map_err(|e| AppError::Storage(format!("获取屏幕列表失败: {e}")))?;

    let result: Vec<ScreenInfo> = screens
        .iter()
        .map(|s| ScreenInfo {
            id: s.display_info.id,
            name: format!("Screen_{}", s.display_info.id),
            x: s.display_info.x,
            y: s.display_info.y,
            width: s.display_info.width as i32,
            height: s.display_info.height as i32,
            is_primary: s.display_info.is_primary,
        })
        .collect();

    Ok(result)
}

/// 屏幕信息
#[derive(Debug, Clone, serde::Serialize)]
pub struct ScreenInfo {
    pub id: u32,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub is_primary: bool,
}

/// 裁剪图像
fn crop_image(
    image: &screenshots::image::ImageBuffer<screenshots::image::Rgba<u8>, Vec<u8>>,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) -> AppResult<screenshots::image::ImageBuffer<screenshots::image::Rgba<u8>, Vec<u8>>> {
    use screenshots::image::GenericImageView;

    let img_width = image.width() as i32;
    let img_height = image.height() as i32;

    // 边界检查
    let x = x.max(0);
    let y = y.max(0);
    let width = width.min(img_width - x);
    let height = height.min(img_height - y);

    if width <= 0 || height <= 0 {
        return Err(AppError::Storage("裁剪区域超出屏幕范围".to_owned()));
    }

    let sub_image = image.view(x as u32, y as u32, width as u32, height as u32);
    Ok(sub_image.to_image())
}

/// 落盘用的 JPEG 质量（UI 取证不需要无损）。
///
/// 实测：1920×1080 UI 截图 PNG 常是 300~800 KB，JPEG q85 只有 60~150 KB。
/// 差的是同一份画面的体积，不是信息量 —— 取的一条边锥糊涂（“看不清文字”）
/// 属于质量设太低，q85 在文字边缘上没有可见损失。
pub const JPEG_QUALITY: u8 = 85;

/// 将图像转换为 JPEG 字节（RGBA → **白底合成** → JPEG）。
///
/// ⚠️ JPEG **不支持 alpha**：`PrintWindow` / CDP 取出来的像素常常带透明或半透明边，
/// 编码前必须先把 alpha 拍到背景上。这里固定用**白底**：
/// 直接丢 alpha 的话透明区域会变成**黑块** —— 那不是压缩损失，是把画面改错了。
pub fn image_to_jpeg_bytes(
    image: &screenshots::image::ImageBuffer<screenshots::image::Rgba<u8>, Vec<u8>>,
) -> AppResult<Vec<u8>> {
    let rgb = flatten_on_white(image);
    let (w, h) = (image.width(), image.height());
    let buf: screenshots::image::ImageBuffer<screenshots::image::Rgb<u8>, Vec<u8>> =
        screenshots::image::ImageBuffer::from_raw(w, h, rgb)
            .ok_or_else(|| AppError::Storage("RGB 图缓冲构造失败".to_owned()))?;

    use std::io::Cursor;
    let mut cursor = Cursor::new(Vec::new());
    buf.write_to(
        &mut cursor,
        screenshots::image::ImageOutputFormat::Jpeg(JPEG_QUALITY),
    )
    .map_err(|e| AppError::Storage(format!("JPEG 编码失败: {e}")))?;
    Ok(cursor.into_inner())
}

/// RGBA → RGB（按 alpha 线性混到白底）。
fn flatten_on_white(
    image: &screenshots::image::ImageBuffer<screenshots::image::Rgba<u8>, Vec<u8>>,
) -> Vec<u8> {
    let mut out = Vec::with_capacity((image.width() * image.height() * 3) as usize);
    for px in image.as_raw().chunks_exact(4) {
        let alpha = px[3] as f32 / 255.0;
        for channel in &px[0..3] {
            let mixed = (*channel as f32) * alpha + 255.0 * (1.0 - alpha);
            out.push(mixed.round().clamp(0.0, 255.0) as u8);
        }
    }
    out
}

/// 将图像转换为 PNG 字节
fn image_to_png_bytes(
    image: &screenshots::image::ImageBuffer<screenshots::image::Rgba<u8>, Vec<u8>>,
) -> AppResult<Vec<u8>> {
    use std::io::Cursor;

    let mut buffer = Cursor::new(Vec::new());
    image
        .write_to(&mut buffer, screenshots::image::ImageFormat::Png)
        .map_err(|e| AppError::Storage(format!("PNG 编码失败: {e}")))?;
    Ok(buffer.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 跨屏矩形要按屏切开：每块屏上的交集 + 在画布上的落点。
    #[test]
    fn cross_screen_rect_is_split_per_screen() {
        // 两块屏：主屏 (0,0,1920,1080)，右边那块 (1920,0,1920,1080)
        let screens = [(0i32, 0i32, 1920i32, 1080i32), (1920, 0, 1920, 1080)];
        // 矩形横跨交界：x=1800 → 2200
        let pieces = split_rect_by_screen_rects(&screens, 1800, 100, 400, 200);
        assert_eq!(pieces.len(), 2, "应当切成两块");
        // 第一块：屏内 x=1800，宽 120，画布落点 x=0
        assert_eq!((pieces[0].1, pieces[0].3, pieces[0].5), (1800, 120, 0));
        // 第二块：屏内 x=0，宽 280，画布落点 x=120
        assert_eq!((pieces[1].1, pieces[1].3, pieces[1].5), (0, 280, 120));
        // 两块拼起来的宽度 = 原矩形宽度
        let total: i32 = pieces.iter().map(|p| p.3).sum();
        assert_eq!(total, 400);
    }

    /// 完全落在单屏内的矩形 ⇒ 只切出一块（走原来的单屏路径，不做拼接）。
    #[test]
    fn single_screen_rect_stays_one_piece() {
        let screens = [(0i32, 0i32, 1920i32, 1080i32), (1920, 0, 1920, 1080)];
        let pieces = split_rect_by_screen_rects(&screens, 100, 100, 200, 200);
        assert_eq!(pieces.len(), 1);
        assert_eq!(pieces[0].0, 0);
    }

    /// 矩形跨到**左上方**的屏（负坐标的副屏）也要切对。
    #[test]
    fn rect_crossing_negative_origin_is_split() {
        let screens = [(-1920i32, 0i32, 1920i32, 1080i32), (0, 0, 1920, 1080)];
        // 矩形 x=-100 → 200：左边 100 像素在负坐标屏上，右边 200 在主屏上
        let pieces = split_rect_by_screen_rects(&screens, -100, 0, 300, 100);
        assert_eq!(pieces.len(), 2);
        // 第一块（负坐标屏）：屏内 x=1820（-100 - (-1920)），宽 100，画布落点 0
        assert_eq!((pieces[0].1, pieces[0].3, pieces[0].5), (1820, 100, 0));
        // 第二块（主屏）：屏内 x=0，宽 200，画布落点 100
        assert_eq!((pieces[1].1, pieces[1].3, pieces[1].5), (0, 200, 100));
    }

    /// 读「门面 `<module>.rs` + 同名子目录 `<module>/*.rs`」整个模块树，拼成一个文本。
    ///
    /// 🔴 必须按**目录**扫，不能写死文件名：这些模块按 §3.9 拆过一次
    /// （`uia.rs` → `uia/windows_only.rs`），只读顶层门面的守卫在拆分后会**假红** ——
    /// 取帧调用点搬进子文件后门面里再也搜不到 `capture_for_window(`，
    /// 于是守卫红得毫无道理（本次 `screenshot_callsites_use_router` 正是这样红的）。
    /// 反过来写死文件名也可能**假绿**：调用点还在子文件里被绕过也看不出来。
    fn read_module_tree(module: &str) -> String {
        use std::io::Read as _;
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/computeruse");
        let mut text = String::new();
        for path in module_files(&root, module) {
            text.push('\n');
            let mut f = std::fs::File::open(&path)
                .unwrap_or_else(|e| panic!("{} 应可读: {e}", path.display()));
            f.read_to_string(&mut text)
                .unwrap_or_else(|e| panic!("{} 应可读: {e}", path.display()));
        }
        text
    }

    /// 模块树的文件清单：门面 + 同名子目录下的 `*.rs`（排序，保证扫描顺序可复现）。
    fn module_files(root: &std::path::Path, module: &str) -> Vec<std::path::PathBuf> {
        let facade = root.join(format!("{module}.rs"));
        assert!(facade.is_file(), "{module}.rs 门面应存在");
        let mut files = vec![facade];
        let dir = root.join(module);
        if dir.is_dir() {
            let mut children: Vec<_> = std::fs::read_dir(&dir)
                .unwrap_or_else(|e| panic!("{} 应可读: {e}", dir.display()))
                .filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.extension().map(|x| x == "rs").unwrap_or(false))
                .collect();
            children.sort();
            files.extend(children);
        }
        files
    }

    /// `automation` 模块树（该模块已按体积上限拆分）。
    fn read_automation_tree() -> String {
        read_module_tree("automation")
    }

    #[test]
    fn test_list_screens() {
        // 测试屏幕枚举
        let result = list_screens();
        // 在有屏幕的环境下应该成功
        if let Ok(screens) = result {
            assert!(!screens.is_empty(), "应该至少有一个屏幕");
            println!("检测到 {} 个屏幕", screens.len());
            for s in &screens {
                println!(
                    "  屏幕 {}: {} ({}x{}, primary={})",
                    s.id, s.name, s.width, s.height, s.is_primary
                );
            }
        }
    }

    #[test]
    fn test_capture_primary_screen() {
        // 测试主屏幕截图
        let result = capture_primary_screen();
        if let Ok(screenshot) = result {
            assert_eq!(screenshot.format, "png");
            assert!(screenshot.width > 0);
            assert!(screenshot.height > 0);
            assert!(!screenshot.base64.is_empty());
            println!("截图成功: {}x{}", screenshot.width, screenshot.height);
        }
    }

    /// 🔴 取帧路由检查（方案 §10 `screenshot_callsites_use_router`）。
    ///
    /// 三个会抓窗口的模块不得直接调 `capture_window` —— 那条路的第一个分支是
    /// "Chromium 走 CDP"，绕过去在 WebView2 上只会拿到窗口背景层（P0 实测，
    /// 而且它会伪装成成功：颜色统计看着完全正常）。
    ///
    /// 允许存在的例外只有 `screen_capture.rs` 自己（路由的实现方）与旧实现的兜底调用。
    #[test]
    fn screenshot_callsites_use_router() {
        let direct = concat!("screen_capture::capture_window", "(");
        let routed = concat!("capture_for_window", "(");

        // automation / uia 都已拆成门面 + 子文件，一律按整个模块树读（见 read_module_tree）。
        let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let assert_mod = std::fs::read_to_string(base.join("computeruse/assert.rs"))
            .unwrap_or_else(|e| panic!("assert.rs 应可读: {e}"));

        for (name, text) in [
            ("computeruse/automation 模块（门面 + 子文件）", read_automation_tree()),
            ("computeruse/uia 模块（门面 + 子文件）", read_module_tree("uia")),
            ("computeruse/assert.rs", assert_mod),
        ] {
            assert!(
                !text.contains(direct),
                "{name} 直接调了 capture_window —— 必须改走 capture_for_window，\
                 否则 Chromium/WebView2 只会截到背景层"
            );
            assert!(
                text.contains(routed),
                "{name} 没有出现统一取帧路由 capture_for_window —— \
                 是不是有人把调用点删了或者换回了旧写法？"
            );
        }
    }

    /// 屏幕级截图必须被隔离闸拦住（隐藏桌面上截出来的是用户屏幕）。
    #[test]
    fn screen_level_capture_is_guarded() {
        let text = read_automation_tree();
        // ⚠️ needle 拆开拼装，否则本测试的源码会数到自己
        let def = concat!("fn guard_screen_level_", "capture(");
        let call = concat!("Self::guard_screen_level_", "capture(");
        assert_eq!(text.matches(def).count(), 1, "应有 1 处定义");
        assert_eq!(
            text.matches(call).count(),
            3,
            "三道闸：区域截图 / 整屏截图 / OCR 的整屏兜底"
        );
    }

    /// 判据不能瞎报：无效 hwnd 上应返回 false 而不是崩溃或报 true。
    #[test]
    fn chromium_detection_is_safe_on_bogus_hwnd() {
        assert!(!window_is_chromium_family(0));
        assert!(!window_is_chromium_family(0xDEAD_BEEF));
    }
}
