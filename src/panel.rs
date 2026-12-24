// 原生 Win32 电量面板：设备列表 + 7/30 天曲线，自适应暗黑模式 + HiDPI，零第三方依赖。
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Mutex;

use crate::device::{Device, Source};
use crate::history::Sample;
use crate::state;
use crate::win::{self, wide};

type HWND = *mut c_void;
type HINSTANCE = *mut c_void;
type HDC = *mut c_void;
type HGDIOBJ = *mut c_void;
type HFONT = *mut c_void;
type HBRUSH = *mut c_void;
type HPEN = *mut c_void;
type ATOM = u16;
type WPARAM = usize;
type LPARAM = isize;
type LRESULT = isize;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct RECT {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct POINT {
    x: i32,
    y: i32,
}

#[repr(C)]
struct SIZE {
    cx: i32,
    cy: i32,
}

#[repr(C)]
struct PAINTSTRUCT {
    hdc: HDC,
    f_erase: i32,
    rc_paint: RECT,
    f_restore: i32,
    f_inc_update: i32,
    rgb_reserved: [u8; 32],
}

#[repr(C)]
struct MINMAXINFO {
    reserved: POINT,
    max_size: POINT,
    max_position: POINT,
    min_track_size: POINT,
    max_track_size: POINT,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SYSTEMTIME {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

#[repr(C)]
struct FILETIME {
    low: u32,
    high: u32,
}

#[repr(C)]
struct TRACKMOUSEEVENT {
    cb_size: u32,
    dw_flags: u32,
    hwnd_track: HWND,
    dw_hover_time: u32,
}

#[repr(C)]
struct WNDCLASSW {
    style: u32,
    lpfn_wnd_proc: Option<unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT>,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: HINSTANCE,
    h_icon: HGDIOBJ,
    h_cursor: HGDIOBJ,
    hbr_background: HBRUSH,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
}

#[link(name = "user32")]
extern "system" {
    fn RegisterClassW(class: *const WNDCLASSW) -> ATOM;
    fn CreateWindowExW(
        ex_style: u32,
        class_name: *const u16,
        window_name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: HWND,
        menu: HGDIOBJ,
        instance: HINSTANCE,
        param: *mut c_void,
    ) -> HWND;
    fn DestroyWindow(hwnd: HWND) -> i32;
    fn DefWindowProcW(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT;
    fn GetClientRect(hwnd: HWND, rect: *mut RECT) -> i32;
    fn BeginPaint(hwnd: HWND, ps: *mut PAINTSTRUCT) -> HDC;
    fn EndPaint(hwnd: HWND, ps: *const PAINTSTRUCT) -> i32;
    fn InvalidateRect(hwnd: HWND, rect: *const RECT, erase: i32) -> i32;
    fn ShowWindow(hwnd: HWND, command: i32) -> i32;
    fn IsIconic(hwnd: HWND) -> i32;
    fn SetForegroundWindow(hwnd: HWND) -> i32;
    fn SetCapture(hwnd: HWND) -> HWND;
    fn ReleaseCapture() -> i32;
    fn ScreenToClient(hwnd: HWND, point: *mut POINT) -> i32;
    fn TrackMouseEvent(event: *mut TRACKMOUSEEVENT) -> i32;
    fn LoadCursorW(instance: HINSTANCE, cursor_name: *const u16) -> HGDIOBJ;
    fn SetWindowPos(
        hwnd: HWND,
        insert_after: HWND,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn FileTimeToSystemTime(file_time: *const FILETIME, system_time: *mut SYSTEMTIME) -> i32;
    fn SystemTimeToTzSpecificLocalTime(
        zone: *const c_void,
        utc: *const SYSTEMTIME,
        local: *mut SYSTEMTIME,
    ) -> i32;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreatePen(style: i32, width: i32, color: u32) -> HPEN;
    fn DeleteObject(object: HGDIOBJ) -> i32;
    fn FillRect(hdc: HDC, rect: *const RECT, brush: HBRUSH) -> i32;
    fn RoundRect(hdc: HDC, left: i32, top: i32, right: i32, bottom: i32, width: i32, height: i32)
        -> i32;
    fn SetBkMode(hdc: HDC, mode: i32) -> i32;
    fn SetTextColor(hdc: HDC, color: u32) -> u32;
    fn SetDCBrushColor(hdc: HDC, color: u32) -> u32;
    fn SetDCPenColor(hdc: HDC, color: u32) -> u32;
    fn TextOutW(hdc: HDC, x: i32, y: i32, text: *const u16, length: i32) -> i32;
    fn CreateFontW(
        height: i32,
        width: i32,
        escapement: i32,
        orientation: i32,
        weight: i32,
        italic: u32,
        underline: u32,
        strikeout: u32,
        charset: u32,
        out_precision: u32,
        clip_precision: u32,
        quality: u32,
        pitch_and_family: u32,
        face: *const u16,
    ) -> HFONT;
    fn SelectObject(hdc: HDC, object: HGDIOBJ) -> HGDIOBJ;
    fn MoveToEx(hdc: HDC, x: i32, y: i32, old: *mut POINT) -> i32;
    fn LineTo(hdc: HDC, x: i32, y: i32) -> i32;
    fn Polyline(hdc: HDC, points: *const POINT, count: i32) -> i32;
    fn GetTextExtentPoint32W(hdc: HDC, text: *const u16, length: i32, size: *mut SIZE) -> i32;
    fn Ellipse(hdc: HDC, left: i32, top: i32, right: i32, bottom: i32) -> i32;
    fn GetStockObject(object: i32) -> HGDIOBJ;
    fn CreateCompatibleDC(hdc: HDC) -> HDC;
    fn CreateCompatibleBitmap(hdc: HDC, width: i32, height: i32) -> HGDIOBJ;
    fn BitBlt(
        dest: HDC,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        src: HDC,
        src_x: i32,
        src_y: i32,
        rop: u32,
    ) -> i32;
    fn DeleteDC(hdc: HDC) -> i32;
}

const SRCCOPY: u32 = 0x00CC_0020;

const WM_DESTROY: u32 = 0x0002;
const WM_SIZE: u32 = 0x0005;
const WM_PAINT: u32 = 0x000F;
const WM_CLOSE: u32 = 0x0010;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_SETTINGCHANGE: u32 = 0x001A;
const WM_GETMINMAXINFO: u32 = 0x0024;
const WM_MOUSEMOVE: u32 = 0x0200;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_LBUTTONDBLCLK: u32 = 0x0203;
const WM_MOUSEWHEEL: u32 = 0x020A;
const WM_CAPTURECHANGED: u32 = 0x0215;
const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_DPICHANGED: u32 = 0x02E0;

const CS_DBLCLKS: u32 = 0x0008;
const IDC_ARROW: usize = 32512;
const TME_LEAVE: u32 = 0x0000_0002;
const WHEEL_DELTA: i32 = 120;
const SW_HIDE: i32 = 0;
const SW_SHOW: i32 = 5;
const SW_RESTORE: i32 = 9;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_NOACTIVATE: u32 = 0x0010;
const WS_CAPTION: u32 = 0x00C0_0000;
const WS_SYSMENU: u32 = 0x0008_0000;
const WS_MINIMIZEBOX: u32 = 0x0002_0000;
const WS_MAXIMIZEBOX: u32 = 0x0001_0000;
const WS_THICKFRAME: u32 = 0x0004_0000;
const PANEL_MIN_WIDTH: i32 = 780;
const PANEL_MIN_HEIGHT: i32 = 460;
const NULL_PEN: i32 = 8;
const DC_BRUSH: i32 = 18;
const DC_PEN: i32 = 19;
const TRANSPARENT: i32 = 1;
const FW_NORMAL: i32 = 400;
const FW_BOLD: i32 = 700;
const DEFAULT_CHARSET: u32 = 1;
const CLEARTYPE_QUALITY: u32 = 5;
const DEFAULT_PITCH: u32 = 0;
const FF_DONTCARE: u32 = 0;

const SECONDS_PER_DAY: u64 = 24 * 60 * 60;
const MIN_VIEW_SPAN: u64 = 600;

const fn rgb(red: u32, green: u32, blue: u32) -> u32 {
    red | (green << 8) | (blue << 16)
}

#[derive(Clone, Copy)]
struct Palette {
    bg: u32,
    card: u32,
    plot_bg: u32,
    tab_inactive: u32,
    text: u32,
    muted: u32,
    grid: u32,
    axis: u32,
    accent: u32,
    accent_text: u32,
    selected: u32,
    tooltip_bg: u32,
    tooltip_text: u32,
    source_bt: u32,
    source_atk: u32,
    source_logi: u32,
    source_qmk: u32,
    source_xbox: u32,
}

const LIGHT: Palette = Palette {
    bg: rgb(248, 246, 245),
    card: rgb(255, 255, 255),
    plot_bg: rgb(251, 252, 253),
    tab_inactive: rgb(243, 244, 246),
    text: rgb(32, 36, 41),
    muted: rgb(112, 120, 130),
    grid: rgb(227, 231, 236),
    axis: rgb(202, 209, 217),
    accent: rgb(237, 123, 47),
    accent_text: rgb(255, 255, 255),
    selected: rgb(253, 240, 229),
    tooltip_bg: rgb(32, 36, 41),
    tooltip_text: rgb(255, 255, 255),
    source_bt: rgb(47, 128, 237),
    source_atk: rgb(242, 153, 74),
    source_logi: rgb(0, 168, 204),
    source_qmk: rgb(138, 92, 246),
    source_xbox: rgb(39, 174, 96),
};

const DARK: Palette = Palette {
    bg: rgb(24, 25, 28),
    card: rgb(34, 36, 41),
    plot_bg: rgb(28, 30, 35),
    tab_inactive: rgb(46, 49, 56),
    text: rgb(238, 240, 244),
    muted: rgb(154, 162, 174),
    grid: rgb(50, 54, 62),
    axis: rgb(82, 88, 100),
    accent: rgb(242, 138, 64),
    accent_text: rgb(255, 255, 255),
    selected: rgb(56, 44, 36),
    tooltip_bg: rgb(54, 58, 68),
    tooltip_text: rgb(246, 248, 250),
    source_bt: rgb(92, 160, 255),
    source_atk: rgb(247, 168, 92),
    source_logi: rgb(56, 205, 235),
    source_qmk: rgb(172, 136, 255),
    source_xbox: rgb(74, 210, 132),
};

impl Palette {
    fn source_color(&self, source: Source) -> u32 {
        match source {
            Source::Bluetooth => self.source_bt,
            Source::Atk => self.source_atk,
            Source::Logitech => self.source_logi,
            Source::Qmk => self.source_qmk,
            Source::Xbox => self.source_xbox,
        }
    }
}

struct FontCache {
    dpi: i32,
    title: isize,
    big: isize,
    body: isize,
    bold: isize,
    small: isize,
}

impl FontCache {
    fn create(dpi: i32) -> Self {
        let face = wide("Microsoft YaHei");
        let make = |size: i32, weight: i32| -> isize {
            unsafe {
                CreateFontW(
                    -scale(size, dpi),
                    0,
                    0,
                    0,
                    weight,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    0,
                    0,
                    CLEARTYPE_QUALITY,
                    DEFAULT_PITCH | FF_DONTCARE,
                    face.as_ptr(),
                ) as isize
            }
        };
        Self {
            dpi,
            title: make(26, FW_BOLD),
            big: make(38, FW_BOLD),
            body: make(15, FW_NORMAL),
            bold: make(15, FW_BOLD),
            small: make(12, FW_NORMAL),
        }
    }

    fn delete(self) {
        unsafe {
            for handle in [self.title, self.big, self.body, self.bold, self.small] {
                if handle != 0 {
                    DeleteObject(handle as HGDIOBJ);
                }
            }
        }
    }
}

static PANEL: AtomicIsize = AtomicIsize::new(0);
static DARK_MODE: AtomicBool = AtomicBool::new(false);
static FONTS: Mutex<Option<FontCache>> = Mutex::new(None);
static UI: Mutex<UiState> = Mutex::new(UiState {
    selected: None,
    range_days: 7,
    view: ViewMode::Auto,
    dragging: false,
    drag_x: 0,
    hover: None,
    tracking_leave: false,
});

#[derive(Clone, Copy, PartialEq, Eq)]
enum ViewMode {
    /// 默认视图：数据只占一小段时自动贴合数据，否则显示整个区间。
    Auto,
    /// 明确的整个区间视图。
    Full,
    /// 用户缩放/平移后的视图，保存可见时长和右边缘距现在的秒数。
    Custom { span: u64, offset: u64 },
}

struct UiState {
    selected: Option<String>,
    range_days: u32,
    view: ViewMode,
    dragging: bool,
    drag_x: i32,
    hover: Option<POINT>,
    tracking_leave: bool,
}

fn scale(px: i32, dpi: i32) -> i32 {
    (px * dpi + 48) / 96
}

fn panel_hwnd() -> HWND {
    PANEL.load(Ordering::SeqCst) as HWND
}

fn lock_ui() -> std::sync::MutexGuard<'static, UiState> {
    UI.lock().unwrap_or_else(|error| error.into_inner())
}

fn current_palette() -> &'static Palette {
    if DARK_MODE.load(Ordering::Relaxed) {
        &DARK
    } else {
        &LIGHT
    }
}

fn ensure_fonts(dpi: i32) -> (HFONT, HFONT, HFONT, HFONT, HFONT) {
    let mut cache = FONTS.lock().unwrap_or_else(|e| e.into_inner());
    let needs_rebuild = cache.as_ref().map_or(true, |f| f.dpi != dpi);
    if needs_rebuild {
        if let Some(old) = cache.take() {
            old.delete();
        }
        *cache = Some(FontCache::create(dpi));
    }
    let f = cache.as_ref().unwrap();
    (
        f.title as HFONT,
        f.big as HFONT,
        f.body as HFONT,
        f.bold as HFONT,
        f.small as HFONT,
    )
}

fn clear_fonts() {
    let mut cache = FONTS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(old) = cache.take() {
        old.delete();
    }
}

pub fn create(instance: HINSTANCE) {
    if !panel_hwnd().is_null() {
        return;
    }
    let dark = win::is_dark_mode();
    DARK_MODE.store(dark, Ordering::Relaxed);

    let class_name = wide("BatteryHubRustPanel");
    let class = WNDCLASSW {
        // 需要 CS_DBLCLKS，双击曲线区域才会收到 WM_LBUTTONDBLCLK。
        style: CS_DBLCLKS,
        lpfn_wnd_proc: Some(panel_proc),
        cb_cls_extra: 0,
        cb_wnd_extra: 0,
        h_instance: instance,
        h_icon: null_mut(),
        h_cursor: unsafe { LoadCursorW(null_mut(), IDC_ARROW as *const u16) },
        hbr_background: null_mut(),
        lpsz_menu_name: null_mut(),
        lpsz_class_name: class_name.as_ptr(),
    };
    if unsafe { RegisterClassW(&class) } == 0 {
        return;
    }
    let title = wide("Battery Hub Rust - 电量历史");
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_CAPTION
                | WS_SYSMENU
                | WS_MINIMIZEBOX
                | WS_MAXIMIZEBOX
                | WS_THICKFRAME,
            60,
            40,
            PANEL_MIN_WIDTH,
            PANEL_MIN_HEIGHT,
            null_mut(),
            null_mut(),
            instance,
            null_mut(),
        )
    };
    if !hwnd.is_null() {
        PANEL.store(hwnd as isize, Ordering::SeqCst);
        let dpi = win::window_dpi(hwnd);
        if dpi > 96 {
            unsafe {
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    0,
                    0,
                    scale(PANEL_MIN_WIDTH, dpi),
                    scale(PANEL_MIN_HEIGHT, dpi),
                    SWP_NOZORDER | SWP_NOACTIVATE | 0x0002, // SWP_NOMOVE
                );
            }
        }
        win::apply_window_theme(hwnd, dark);
    }
}

pub fn destroy() {
    let hwnd = PANEL.swap(0, Ordering::SeqCst) as HWND;
    if !hwnd.is_null() {
        unsafe {
            DestroyWindow(hwnd);
        }
    }
    clear_fonts();
}

pub fn refresh_theme() {
    let dark = win::is_dark_mode();
    let changed = DARK_MODE.swap(dark, Ordering::Relaxed) != dark;
    let hwnd = panel_hwnd();
    if !hwnd.is_null() {
        win::apply_window_theme(hwnd, dark);
        if changed {
            unsafe {
                InvalidateRect(hwnd, null_mut(), 0);
            }
        }
    }
}

pub fn show() {
    let hwnd = panel_hwnd();
    if hwnd.is_null() {
        return;
    }
    refresh_theme();
    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        } else {
            ShowWindow(hwnd, SW_SHOW);
        }
        SetForegroundWindow(hwnd);
        InvalidateRect(hwnd, null_mut(), 0);
    }
}

pub fn invalidate() {
    let hwnd = panel_hwnd();
    if !hwnd.is_null() {
        unsafe {
            InvalidateRect(hwnd, null_mut(), 0);
        }
    }
}

#[derive(Clone, Copy)]
struct Layout {
    dpi: i32,
    sidebar: RECT,
    chart: RECT,
    plot: RECT,
    tab7: RECT,
    tab30: RECT,
    row_height: i32,
    max_rows: usize,
}

fn layout(client: &RECT, dpi: i32) -> Layout {
    let s = |v: i32| scale(v, dpi);
    let width = client.right.max(s(700));
    let height = client.bottom.max(s(420));
    let sidebar = RECT {
        left: s(16),
        top: s(88),
        right: s(226),
        bottom: height - s(16),
    };
    let chart = RECT {
        left: s(242),
        top: s(88),
        right: width - s(16),
        bottom: height - s(16),
    };
    let tab30 = RECT {
        left: chart.right - s(78),
        top: chart.top + s(18),
        right: chart.right - s(18),
        bottom: chart.top + s(48),
    };
    let tab7 = RECT {
        left: tab30.left - s(68),
        top: tab30.top,
        right: tab30.left - s(6),
        bottom: tab30.bottom,
    };
    let plot = RECT {
        left: chart.left + s(42),
        top: chart.top + s(108),
        right: chart.right - s(22),
        bottom: chart.bottom - s(80),
    };
    let row_height = s(52).max(1);
    let max_rows = ((sidebar.bottom - sidebar.top) / row_height).max(1) as usize;
    Layout {
        dpi,
        sidebar,
        chart,
        plot,
        tab7,
        tab30,
        row_height,
        max_rows,
    }
}

/// 零 GDI 对象分配填充矩形（使用 DC_BRUSH）。
fn fill_rect(hdc: HDC, rect: &RECT, color: u32) {
    unsafe {
        let brush = GetStockObject(DC_BRUSH);
        SetDCBrushColor(hdc, color);
        FillRect(hdc, rect, brush);
    }
}

/// 零 GDI 对象分配圆角矩形（使用 DC_BRUSH + NULL_PEN）。
fn round_rect(hdc: HDC, rect: &RECT, color: u32, radius: i32) {
    unsafe {
        let old_brush = SelectObject(hdc, GetStockObject(DC_BRUSH));
        let old_pen = SelectObject(hdc, GetStockObject(NULL_PEN));
        SetDCBrushColor(hdc, color);
        RoundRect(
            hdc,
            rect.left,
            rect.top,
            rect.right,
            rect.bottom,
            radius,
            radius,
        );
        SelectObject(hdc, old_brush);
        SelectObject(hdc, old_pen);
    }
}

fn line(hdc: HDC, x1: i32, y1: i32, x2: i32, y2: i32, color: u32) {
    unsafe {
        let old = SelectObject(hdc, GetStockObject(DC_PEN));
        SetDCPenColor(hdc, color);
        MoveToEx(hdc, x1, y1, null_mut());
        LineTo(hdc, x2, y2);
        SelectObject(hdc, old);
    }
}

fn polyline(hdc: HDC, points: &[POINT], color: u32, width: i32) {
    if points.len() < 2 {
        return;
    }
    let pen = unsafe { CreatePen(0, width.max(1), color) };
    if pen.is_null() {
        return;
    }
    unsafe {
        let old = SelectObject(hdc, pen);
        Polyline(hdc, points.as_ptr(), points.len() as i32);
        SelectObject(hdc, old);
        DeleteObject(pen);
    }
}

fn dot(hdc: HDC, x: i32, y: i32, r: i32, color: u32) {
    unsafe {
        let old_brush = SelectObject(hdc, GetStockObject(DC_BRUSH));
        let old_pen = SelectObject(hdc, GetStockObject(NULL_PEN));
        SetDCBrushColor(hdc, color);
        Ellipse(hdc, x - r, y - r, x + r, y + r);
        SelectObject(hdc, old_brush);
        SelectObject(hdc, old_pen);
    }
}

/// 优先在栈上编码 UTF-16，避免每帧几十次小 Vec 堆分配。
fn with_utf16<R>(value: &str, f: impl FnOnce(&[u16]) -> R) -> R {
    let mut stack = [0u16; 128];
    let mut len = 0usize;
    let mut overflow = false;
    for unit in value.encode_utf16() {
        if len < stack.len() {
            stack[len] = unit;
            len += 1;
        } else {
            overflow = true;
            break;
        }
    }
    if !overflow {
        f(&stack[..len])
    } else {
        let heap: Vec<u16> = value.encode_utf16().collect();
        f(&heap)
    }
}

fn text(hdc: HDC, font: HFONT, color: u32, x: i32, y: i32, value: &str) {
    with_utf16(value, |data| unsafe {
        let old = SelectObject(hdc, font);
        SetTextColor(hdc, color);
        SetBkMode(hdc, TRANSPARENT);
        TextOutW(hdc, x, y, data.as_ptr(), data.len() as i32);
        SelectObject(hdc, old);
    });
}

fn text_width(hdc: HDC, font: HFONT, value: &str) -> i32 {
    with_utf16(value, |data| {
        let mut size = SIZE { cx: 0, cy: 0 };
        unsafe {
            let old = SelectObject(hdc, font);
            GetTextExtentPoint32W(hdc, data.as_ptr(), data.len() as i32, &mut size);
            SelectObject(hdc, old);
        }
        size.cx
    })
}

fn fit_text(hdc: HDC, font: HFONT, value: &str, max_width: i32) -> String {
    if text_width(hdc, font, value) <= max_width {
        return value.to_string();
    }
    let mut buf = String::with_capacity(value.len() + 3);
    let mut accepted_len = 0usize;
    for ch in value.chars() {
        buf.truncate(accepted_len);
        buf.push(ch);
        let next_len = buf.len();
        buf.push('…');
        if text_width(hdc, font, &buf) > max_width {
            buf.truncate(accepted_len);
            buf.push('…');
            return buf;
        }
        accepted_len = next_len;
    }
    buf.truncate(accepted_len);
    buf.push('…');
    buf
}

fn selected_device(devices: &[Device]) -> Option<String> {
    let mut ui = lock_ui();
    if ui
        .selected
        .as_ref()
        .map_or(true, |id| !devices.iter().any(|device| &device.id == id))
    {
        ui.selected = devices.first().map(|device| device.id.clone());
    }
    ui.selected.clone()
}

fn selected_range() -> u32 {
    lock_ui().range_days
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn max_span(range_days: u32) -> u64 {
    u64::from(range_days.max(1)) * SECONDS_PER_DAY
}

fn clamp_view(span: u64, offset: u64, max: u64) -> (u64, u64) {
    let span = span.clamp(MIN_VIEW_SPAN.min(max), max);
    let offset = offset.min(max.saturating_sub(span));
    (span, offset)
}

/// 数据只覆盖很短一段时，默认贴合数据，而不是把几小时压进 7 天的横轴。
fn auto_view(samples: &[Sample], now: u64, max: u64) -> Option<(u64, u64)> {
    let first = samples.first()?.at;
    let last = samples.last()?.at;
    let raw = last.saturating_sub(first);
    if raw == 0 || raw.saturating_mul(3) >= max {
        return None;
    }
    let pad = (raw / 8).max(300);
    let span = (raw + pad * 2).clamp(MIN_VIEW_SPAN, max);
    let end = last.saturating_add(pad).min(now);
    let offset = now.saturating_sub(end).min(max.saturating_sub(span));
    Some((span, offset))
}

fn resolve_view(range_days: u32, samples: &[Sample], now: u64) -> (u64, u64) {
    let max = max_span(range_days);
    let mode = lock_ui().view;
    match mode {
        ViewMode::Full => (max, 0),
        ViewMode::Custom { span, offset } => clamp_view(span, offset, max),
        ViewMode::Auto => auto_view(samples, now, max)
            .map(|(span, offset)| clamp_view(span, offset, max))
            .unwrap_or((max, 0)),
    }
}

/// Unix 秒 -> 本地时间。失败时返回 None，由调用方退化成 UTC。
fn local_time(ts: u64) -> Option<SYSTEMTIME> {
    const EPOCH_DIFF: u64 = 11_644_473_600;
    let ticks = (u128::from(ts) + u128::from(EPOCH_DIFF)) * 10_000_000;
    let file_time = FILETIME {
        low: (ticks & 0xFFFF_FFFF) as u32,
        high: (ticks >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    unsafe {
        if FileTimeToSystemTime(&file_time, &mut utc) == 0 {
            return None;
        }
        if SystemTimeToTzSpecificLocalTime(null(), &utc, &mut local) == 0 {
            return None;
        }
    }
    Some(local)
}

fn seconds_of_day(st: &SYSTEMTIME) -> u64 {
    u64::from(st.hour) * 3600 + u64::from(st.minute) * 60 + u64::from(st.second)
}

fn format_clock(st: &SYSTEMTIME) -> String {
    format!("{:02}:{:02}", st.hour, st.minute)
}

fn same_local_day(first: u64, second: u64) -> bool {
    match (local_time(first), local_time(second)) {
        (Some(a), Some(b)) => a.year == b.year && a.month == b.month && a.day == b.day,
        _ => true,
    }
}

fn format_datetime(ts: u64, with_date: bool) -> String {
    match local_time(ts) {
        Some(st) => {
            if with_date {
                format!("{}月{}日 {}", st.month, st.day, format_clock(&st))
            } else {
                format_clock(&st)
            }
        }
        None => {
            let seconds = ts % SECONDS_PER_DAY;
            format!("{:02}:{:02}", seconds / 3600, (seconds % 3600) / 60)
        }
    }
}

/// 选一个让刻度数量不超过 max_ticks 的“整”步长。
fn tick_step(span: u64, max_ticks: usize) -> u64 {
    const STEPS: [u64; 16] = [
        60, 120, 300, 600, 900, 1_800, 3_600, 7_200, 10_800, 21_600, 43_200, 86_400, 172_800,
        259_200, 345_600, 604_800,
    ];
    let max_ticks = max_ticks.max(1) as u64;
    for step in STEPS {
        if span / step <= max_ticks {
            return step;
        }
    }
    STEPS[STEPS.len() - 1]
}

/// 按本地时间的整点/整日对齐刻度。
fn build_ticks(start: u64, end: u64, max_ticks: usize) -> Vec<(u64, String)> {
    let span = end.saturating_sub(start).max(1);
    let step = tick_step(span, max_ticks);
    let Some(local) = local_time(start) else {
        return Vec::new();
    };
    let midnight = start.saturating_sub(seconds_of_day(&local));
    let mut at = midnight + (start.saturating_sub(midnight) + step - 1) / step * step;
    let mut ticks = Vec::new();
    while at <= end && ticks.len() < 64 {
        if let Some(st) = local_time(at) {
            let label = if step >= SECONDS_PER_DAY {
                format!("{}月{}日", st.month, st.day)
            } else if span > SECONDS_PER_DAY {
                format!("{}/{} {}", st.month, st.day, format_clock(&st))
            } else {
                format_clock(&st)
            };
            ticks.push((at, label));
        }
        at += step;
    }
    ticks
}

fn paint(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = unsafe { zeroed() };
    let win_dc = unsafe { BeginPaint(hwnd, &mut ps) };
    if win_dc.is_null() {
        return;
    }

    let mut client = RECT::default();
    unsafe {
        GetClientRect(hwnd, &mut client);
    }
    if client.right <= 0 || client.bottom <= 0 {
        unsafe { EndPaint(hwnd, &ps) };
        return;
    }

    // 双缓冲：整屏先画在内存位图上，最后一次 BitBlt 送到窗口，避免闪烁。
    let mem_dc = unsafe { CreateCompatibleDC(win_dc) };
    let bitmap = if mem_dc.is_null() {
        null_mut()
    } else {
        unsafe { CreateCompatibleBitmap(win_dc, client.right, client.bottom) }
    };
    let previous = if bitmap.is_null() {
        null_mut()
    } else {
        unsafe { SelectObject(mem_dc, bitmap) }
    };
    let hdc = if mem_dc.is_null() || bitmap.is_null() {
        win_dc
    } else {
        mem_dc
    };

    let dpi = win::window_dpi(hwnd);
    paint_content(hdc, &client, dpi);

    unsafe {
        if !mem_dc.is_null() && !bitmap.is_null() {
            BitBlt(
                win_dc,
                0,
                0,
                client.right,
                client.bottom,
                mem_dc,
                0,
                0,
                SRCCOPY,
            );
            if !previous.is_null() {
                SelectObject(mem_dc, previous);
            }
            DeleteObject(bitmap);
        }
        if !mem_dc.is_null() {
            DeleteDC(mem_dc);
        }
        EndPaint(hwnd, &ps);
    }
}

fn paint_content(hdc: HDC, client: &RECT, dpi: i32) {
    let s = |v: i32| scale(v, dpi);
    let pal = current_palette();
    let (font_title, font_big, font_body, font_bold, font_small) = ensure_fonts(dpi);

    fill_rect(hdc, client, pal.bg);
    let layout = layout(client, dpi);
    let devices = state::devices();
    let selected = selected_device(&devices);
    let range_days = selected_range();

    text(hdc, font_title, pal.text, s(20), s(10), "Battery Hub");
    let subtitle = match crate::festival::current() {
        Some(f) => format!("{} · 电量历史与趋势", f.greeting()),
        None => "电量历史与趋势".to_string(),
    };
    text(hdc, font_body, pal.muted, s(20), s(42), &subtitle);
    let status = "60 秒采样 · 30 天保留";
    let status_width = text_width(hdc, font_small, status);
    text(
        hdc,
        font_small,
        pal.muted,
        client.right - status_width - s(20),
        s(16),
        status,
    );

    text(hdc, font_bold, pal.muted, s(20), s(68), "设备");
    if devices.is_empty() {
        text(hdc, font_body, pal.muted, s(20), s(98), "未发现设备");
    } else {
        for (index, device) in devices.iter().take(layout.max_rows).enumerate() {
            let top = layout.sidebar.top + index as i32 * layout.row_height;
            let row = RECT {
                left: layout.sidebar.left,
                top,
                right: layout.sidebar.right,
                bottom: top + layout.row_height - s(8),
            };
            let is_selected = selected.as_deref() == Some(device.id.as_str());
            round_rect(
                hdc,
                &row,
                if is_selected { pal.selected } else { pal.card },
                s(10),
            );
            fill_rect(
                hdc,
                &RECT {
                    left: row.left + s(8),
                    top: row.top + s(12),
                    right: row.left + s(12),
                    bottom: row.bottom - s(12),
                },
                if device.connected {
                    pal.source_color(device.source)
                } else {
                    pal.grid
                },
            );
            let name_width = row.right - row.left - s(78);
            let name = fit_text(hdc, font_bold, &device.name, name_width);
            text(
                hdc,
                font_bold,
                if device.connected { pal.text } else { pal.muted },
                row.left + s(22),
                row.top + s(7),
                &name,
            );
            let percent = if device.has_reading {
                format!("{}%", device.capacity)
            } else {
                "--".to_string()
            };
            let percent_width = text_width(hdc, font_bold, &percent);
            text(
                hdc,
                font_bold,
                if device.connected && device.has_reading {
                    pal.source_color(device.source)
                } else {
                    pal.muted
                },
                row.right - percent_width - s(12),
                row.top + s(7),
                &percent,
            );
            let detail = if !device.has_reading {
                format!("{} · 待读取", device.source.label())
            } else if !device.connected {
                format!("{} · 离线", device.source.label())
            } else {
                device.source.label().to_string()
            };
            text(
                hdc,
                font_small,
                pal.muted,
                row.left + s(22),
                row.top + s(27),
                &detail,
            );
        }
    }

    round_rect(hdc, &layout.chart, pal.card, s(14));

    if let Some(selected_id) = selected {
        let Some(device) = devices.iter().find(|device| device.id == selected_id) else {
            return;
        };
        let heading = fit_text(
            hdc,
            font_title,
            &device.name,
            (layout.tab7.left - (layout.chart.left + s(24)) - s(12)).max(s(100)),
        );
        text(
            hdc,
            font_title,
            pal.text,
            layout.chart.left + s(24),
            layout.chart.top + s(18),
            &heading,
        );
        let accent = if device.connected && device.has_reading {
            pal.source_color(device.source)
        } else {
            pal.muted
        };
        let percent = if device.has_reading {
            format!("{}%", device.capacity)
        } else {
            "--".to_string()
        };
        let percent_width = text_width(hdc, font_big, &percent);
        text(
            hdc,
            font_big,
            accent,
            layout.chart.left + s(24),
            layout.chart.top + s(50),
            &percent,
        );
        let detail = if !device.has_reading {
            format!("{} · 待读取", device.source.label())
        } else if !device.connected {
            format!("{} · 离线", device.source.label())
        } else {
            device.source.label().to_string()
        };
        text(
            hdc,
            font_small,
            accent,
            layout.chart.left + s(24) + percent_width + s(14),
            layout.chart.top + s(72),
            &detail,
        );

        draw_range_tab(
            hdc,
            &layout.tab7,
            "近 7 天",
            range_days == 7,
            font_small,
            pal,
            dpi,
        );
        draw_range_tab(
            hdc,
            &layout.tab30,
            "近 30 天",
            range_days == 30,
            font_small,
            pal,
            dpi,
        );

        let samples = state::samples(&selected_id);
        let now = now_secs();
        let (span, offset) = resolve_view(range_days, &samples, now);
        let end = now.saturating_sub(offset);
        let start = end.saturating_sub(span);
        let hover = lock_ui().hover;
        draw_chart(
            hdc,
            &layout,
            device.source,
            &samples,
            (start, end),
            hover,
            font_small,
            font_body,
            pal,
        );
    } else {
        text(
            hdc,
            font_title,
            pal.text,
            layout.chart.left + s(24),
            layout.chart.top + s(18),
            "电量历史",
        );
        text(
            hdc,
            font_body,
            pal.muted,
            layout.chart.left + s(24),
            layout.chart.top + s(62),
            "接入设备后会自动记录，每 60 秒一个点",
        );
    }
}

fn draw_range_tab(
    hdc: HDC,
    rect: &RECT,
    label: &str,
    active: bool,
    font: HFONT,
    pal: &Palette,
    dpi: i32,
) {
    let active_color = crate::festival::current()
        .map(|f| f.accent(DARK_MODE.load(Ordering::Relaxed)))
        .unwrap_or(pal.accent);
    round_rect(
        hdc,
        rect,
        if active { active_color } else { pal.tab_inactive },
        scale(8, dpi),
    );
    let width = text_width(hdc, font, label);
    let x = rect.left + ((rect.right - rect.left - width) / 2);
    let y = rect.top + ((rect.bottom - rect.top - scale(14, dpi)) / 2);
    text(
        hdc,
        font,
        if active { pal.accent_text } else { pal.muted },
        x,
        y,
        label,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_chart(
    hdc: HDC,
    layout: &Layout,
    source: Source,
    samples: &[Sample],
    view: (u64, u64),
    hover: Option<POINT>,
    font_small: HFONT,
    font_body: HFONT,
    pal: &Palette,
) {
    let s = |v: i32| scale(v, layout.dpi);
    let plot = layout.plot;
    let start = view.0.max(1);
    let end = view.1.max(start + 1);
    let now = now_secs();

    fill_rect(hdc, &plot, pal.plot_bg);
    for step in 0..=4 {
        let y = plot.top + (plot.bottom - plot.top) * step / 4;
        line(hdc, plot.left, y, plot.right, y, pal.grid);
        let label = format!("{}", 100 - step * 25);
        let width = text_width(hdc, font_small, &label);
        text(
            hdc,
            font_small,
            pal.muted,
            plot.left - width - s(10),
            y - s(7),
            &label,
        );
    }
    line(hdc, plot.left, plot.bottom, plot.right, plot.bottom, pal.grid);

    let duration = end.saturating_sub(start).max(1) as f64;
    let width_px = (plot.right - plot.left).max(1) as f64;
    let height_px = (plot.bottom - plot.top).max(1) as f64;
    let x_of = |at: u64| -> i32 {
        let ratio = (at.saturating_sub(start) as f64 / duration).clamp(0.0, 1.0);
        plot.left + (ratio * width_px) as i32
    };
    let y_of = |capacity: u8| -> i32 {
        plot.bottom - ((capacity.min(100) as f64 / 100.0) * height_px) as i32
    };

    let with_date = end.saturating_sub(start) >= SECONDS_PER_DAY || !same_local_day(start, end);
    let left_label = format_datetime(start, with_date);
    text(
        hdc,
        font_small,
        pal.muted,
        plot.left,
        plot.bottom + s(9),
        &left_label,
    );
    let right_label = if end.saturating_add(60) >= now {
        "现在".to_string()
    } else {
        format_datetime(end, with_date)
    };
    let right_width = text_width(hdc, font_small, &right_label);
    text(
        hdc,
        font_small,
        pal.muted,
        plot.right - right_width,
        plot.bottom + s(9),
        &right_label,
    );

    let max_ticks = (((plot.right - plot.left) / s(70).max(1)).max(2)) as usize;
    let mut occupied = plot.left + text_width(hdc, font_small, &left_label) + s(14);
    let right_edge = plot.right - right_width - s(14);
    for (at, label) in build_ticks(start, end, max_ticks) {
        let x = x_of(at);
        let width = text_width(hdc, font_small, &label);
        let label_left = x - width / 2;
        if label_left < occupied || label_left + width > right_edge {
            continue;
        }
        line(hdc, x, plot.bottom, x, plot.bottom + s(4), pal.axis);
        text(
            hdc,
            font_small,
            pal.muted,
            label_left,
            plot.bottom + s(9),
            &label,
        );
        occupied = label_left + width + s(14);
    }

    let end_limit = end.saturating_add(60);
    let visible_start = samples.partition_point(|sample| sample.at < start);
    let visible_end = samples.partition_point(|sample| sample.at <= end_limit);
    let visible = &samples[visible_start..visible_end];

    let mut stats_right = layout.chart.left + s(24);
    if visible.is_empty() {
        let message = if samples.is_empty() {
            "还没有历史数据，保持程序运行即可开始记录"
        } else {
            "这个时间段没有采样，滚轮缩小或双击复位"
        };
        let width = text_width(hdc, font_body, message);
        text(
            hdc,
            font_body,
            pal.muted,
            plot.left + (plot.right - plot.left - width) / 2,
            plot.top + (plot.bottom - plot.top) / 2 - s(8),
            message,
        );
    } else {
        let color = pal.source_color(source);
        let line_width = s(2).max(2);
        let dot_r = s(3).max(3);
        let mut segment: Vec<POINT> = Vec::with_capacity(visible.len().min(256));
        let mut previous_at: Option<u64> = None;
        let flush = |segment: &mut Vec<POINT>| {
            if segment.len() == 1 {
                dot(hdc, segment[0].x, segment[0].y, dot_r, color);
            } else if segment.len() >= 2 {
                polyline(hdc, segment, color, line_width);
            }
            segment.clear();
        };

        let mut minimum = u8::MAX;
        let mut maximum = 0u8;
        let mut sum = 0u32;
        for sample in visible {
            minimum = minimum.min(sample.capacity);
            maximum = maximum.max(sample.capacity);
            sum += u32::from(sample.capacity);
            if let Some(previous) = previous_at {
                if sample.at.saturating_sub(previous) > 1800 && !segment.is_empty() {
                    flush(&mut segment);
                }
            }
            segment.push(POINT {
                x: x_of(sample.at),
                y: y_of(sample.capacity),
            });
            previous_at = Some(sample.at);
        }
        flush(&mut segment);

        let average = sum / visible.len().max(1) as u32;
        let stats = format!(
            "最低 {}%    平均 {}%    最高 {}%    {} 个采样",
            minimum,
            average,
            maximum,
            visible.len()
        );
        text(
            hdc,
            font_small,
            pal.muted,
            layout.chart.left + s(24),
            layout.chart.bottom - s(32),
            &stats,
        );
        stats_right = layout.chart.left + s(24) + text_width(hdc, font_small, &stats);

        if let Some(point) = hover {
            if point_in(&plot, point.x, point.y) {
                let mut nearest: Option<(i32, Sample)> = None;
                for sample in visible {
                    let distance = (x_of(sample.at) - point.x).abs();
                    if nearest.as_ref().map_or(true, |(best, _)| distance < *best) {
                        nearest = Some((distance, *sample));
                    }
                }
                if let Some((distance, sample)) = nearest {
                    if distance <= s(60) {
                        let x = x_of(sample.at);
                        let y = y_of(sample.capacity);
                        line(hdc, x, plot.top, x, plot.bottom, pal.axis);
                        dot(hdc, x, y, dot_r, color);
                        let label =
                            format!("{}  {}%", format_datetime(sample.at, true), sample.capacity);
                        let box_width = text_width(hdc, font_small, &label) + s(18);
                        let box_height = s(24);
                        let mut box_left = x + s(12);
                        if box_left + box_width > plot.right {
                            box_left = x - box_width - s(12);
                        }
                        if box_left < plot.left {
                            box_left = plot.left + s(4);
                        }
                        let box_top = plot.top + s(10);
                        let box_rect = RECT {
                            left: box_left,
                            top: box_top,
                            right: box_left + box_width,
                            bottom: box_top + box_height,
                        };
                        round_rect(hdc, &box_rect, pal.tooltip_bg, s(8));
                        text(
                            hdc,
                            font_small,
                            pal.tooltip_text,
                            box_left + s(9),
                            box_top + s(5),
                            &label,
                        );
                    }
                }
            }
        }
    }

    for hint in ["滚轮缩放 · 拖动平移 · 双击复位", "滚轮缩放 · 双击复位"] {
        let hint_width = text_width(hdc, font_small, hint);
        let left = layout.chart.right - s(24) - hint_width;
        if left > stats_right + s(16) {
            text(
                hdc,
                font_small,
                pal.muted,
                left,
                layout.chart.bottom - s(32),
                hint,
            );
            break;
        }
    }
}

fn point_in(rect: &RECT, x: i32, y: i32) -> bool {
    x >= rect.left && x < rect.right && y >= rect.top && y < rect.bottom
}

fn plot_layout(hwnd: HWND) -> (Layout, bool) {
    let mut client = RECT::default();
    unsafe {
        GetClientRect(hwnd, &mut client);
    }
    let dpi = win::window_dpi(hwnd);
    (layout(&client, dpi), client.right > 0)
}

fn zoom(hwnd: HWND, x: i32, y: i32, delta: i32) {
    let (layout, ok) = plot_layout(hwnd);
    if !ok || !point_in(&layout.plot, x, y) {
        return;
    }
    let mut steps = delta / WHEEL_DELTA;
    if steps == 0 && delta != 0 {
        steps = if delta > 0 { 1 } else { -1 };
    }
    if steps == 0 {
        return;
    }

    let range = selected_range();
    let max = max_span(range);
    let now = now_secs();
    let devices = state::devices();
    let Some(selected_id) = selected_device(&devices) else {
        return;
    };
    let samples = state::samples(&selected_id);
    let (span, offset) = resolve_view(range, &samples, now);

    let width = (layout.plot.right - layout.plot.left).max(1) as f64;
    let ratio = ((x - layout.plot.left) as f64 / width).clamp(0.0, 1.0);
    let factor = 1.35_f64.powi(-steps);
    let new_span = ((span as f64) * factor).round().clamp(1.0, max as f64) as u64;

    let view_end = now.saturating_sub(offset);
    let view_start = view_end.saturating_sub(span);
    let anchor = view_start as f64 + ratio * span as f64;
    let new_start = (anchor - ratio * new_span as f64).max(0.0);
    let new_end = new_start + new_span as f64;
    let new_offset = now.saturating_sub(new_end.max(0.0) as u64);

    let (span, offset) = clamp_view(new_span, new_offset, max);
    let mut ui = lock_ui();
    ui.view = if span >= max {
        ViewMode::Full
    } else {
        ViewMode::Custom { span, offset }
    };
    drop(ui);
    unsafe {
        InvalidateRect(hwnd, null_mut(), 0);
    }
}

fn pan(hwnd: HWND, dx: i32) {
    if dx == 0 {
        return;
    }
    let (layout, ok) = plot_layout(hwnd);
    if !ok {
        return;
    }
    let range = selected_range();
    let max = max_span(range);
    let now = now_secs();
    let devices = state::devices();
    let Some(selected_id) = selected_device(&devices) else {
        return;
    };
    let samples = state::samples(&selected_id);
    let (span, offset) = resolve_view(range, &samples, now);
    if span >= max {
        return;
    }
    let width = (layout.plot.right - layout.plot.left).max(1) as f64;
    let shift = f64::from(dx) * span as f64 / width;
    let limit = max.saturating_sub(span) as f64;
    let offset = (offset as f64 + shift).clamp(0.0, limit) as u64;
    let mut ui = lock_ui();
    ui.view = ViewMode::Custom { span, offset };
    drop(ui);
    unsafe {
        InvalidateRect(hwnd, null_mut(), 0);
    }
}

fn on_mouse_move(hwnd: HWND, x: i32, y: i32) {
    let (layout, ok) = plot_layout(hwnd);
    if !ok {
        return;
    }
    let drag = {
        let mut ui = lock_ui();
        if ui.dragging {
            let dx = x - ui.drag_x;
            ui.drag_x = x;
            Some(dx)
        } else {
            None
        }
    };
    if let Some(dx) = drag {
        pan(hwnd, dx);
    }

    let inside = point_in(&layout.plot, x, y);
    let mut track_leave = false;
    let mut changed = false;
    {
        let mut ui = lock_ui();
        let next = if inside { Some(POINT { x, y }) } else { None };
        let same = match (ui.hover, next) {
            (Some(a), Some(b)) => a.x / 4 == b.x / 4 && a.y / 4 == b.y / 4,
            (None, None) => true,
            _ => false,
        };
        if !same {
            ui.hover = next;
            changed = true;
        }
        if inside && !ui.tracking_leave {
            ui.tracking_leave = true;
            track_leave = true;
        }
    }
    if track_leave {
        let mut event = TRACKMOUSEEVENT {
            cb_size: size_of::<TRACKMOUSEEVENT>() as u32,
            dw_flags: TME_LEAVE,
            hwnd_track: hwnd,
            dw_hover_time: 0,
        };
        unsafe {
            TrackMouseEvent(&mut event);
        }
    }
    if changed {
        unsafe {
            InvalidateRect(hwnd, null_mut(), 0);
        }
    }
}

fn click(hwnd: HWND, x: i32, y: i32) {
    let (layout, ok) = plot_layout(hwnd);
    if !ok {
        return;
    }

    if point_in(&layout.plot, x, y) {
        unsafe {
            SetCapture(hwnd);
        }
        let mut ui = lock_ui();
        ui.dragging = true;
        ui.drag_x = x;
        ui.hover = Some(POINT { x, y });
        drop(ui);
        unsafe {
            InvalidateRect(hwnd, null_mut(), 0);
        }
        return;
    }

    let devices = state::devices();

    if point_in(&layout.tab7, x, y) || point_in(&layout.tab30, x, y) {
        let days = if point_in(&layout.tab7, x, y) { 7 } else { 30 };
        let mut ui = lock_ui();
        ui.range_days = days;
        ui.view = ViewMode::Auto;
        drop(ui);
        unsafe {
            InvalidateRect(hwnd, null_mut(), 0);
        }
        return;
    }

    if x >= layout.sidebar.left
        && x < layout.sidebar.right
        && y >= layout.sidebar.top
        && y < layout.sidebar.bottom
    {
        let index = ((y - layout.sidebar.top) / layout.row_height) as usize;
        if index < layout.max_rows {
            if let Some(device) = devices.get(index) {
                let mut ui = lock_ui();
                ui.selected = Some(device.id.clone());
                ui.view = ViewMode::Auto;
                drop(ui);
                unsafe {
                    InvalidateRect(hwnd, null_mut(), 0);
                }
            }
        }
    }
}

unsafe extern "system" fn panel_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_PAINT => {
            paint(hwnd);
            0
        }
        WM_ERASEBKGND => 1,
        WM_SIZE => {
            InvalidateRect(hwnd, null_mut(), 0);
            0
        }
        WM_SETTINGCHANGE => {
            if win::is_theme_change(lparam) {
                refresh_theme();
            }
            0
        }
        WM_DPICHANGED => {
            if lparam != 0 {
                let suggested = &*(lparam as *const RECT);
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    suggested.left,
                    suggested.top,
                    suggested.right - suggested.left,
                    suggested.bottom - suggested.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            InvalidateRect(hwnd, null_mut(), 0);
            0
        }
        WM_GETMINMAXINFO => {
            if lparam != 0 {
                let dpi = win::window_dpi(hwnd);
                let info = &mut *(lparam as *mut MINMAXINFO);
                info.min_track_size.x = scale(PANEL_MIN_WIDTH, dpi);
                info.min_track_size.y = scale(PANEL_MIN_HEIGHT, dpi);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let x = (lparam as u16) as i16 as i32;
            let y = ((lparam >> 16) as u16) as i16 as i32;
            click(hwnd, x, y);
            0
        }
        WM_LBUTTONUP => {
            lock_ui().dragging = false;
            ReleaseCapture();
            0
        }
        WM_LBUTTONDBLCLK => {
            let x = (lparam as u16) as i16 as i32;
            let y = ((lparam >> 16) as u16) as i16 as i32;
            let (layout, _) = plot_layout(hwnd);
            if point_in(&layout.plot, x, y) {
                let mut ui = lock_ui();
                ui.view = ViewMode::Auto;
                ui.dragging = false;
                drop(ui);
                InvalidateRect(hwnd, null_mut(), 0);
            }
            0
        }
        WM_MOUSEMOVE => {
            let x = (lparam as u16) as i16 as i32;
            let y = ((lparam >> 16) as u16) as i16 as i32;
            on_mouse_move(hwnd, x, y);
            0
        }
        WM_MOUSEWHEEL => {
            let x = (lparam as u16) as i16 as i32;
            let y = ((lparam >> 16) as u16) as i16 as i32;
            let delta = ((wparam >> 16) as u16) as i16 as i32;
            let mut point = POINT { x, y };
            ScreenToClient(hwnd, &mut point);
            zoom(hwnd, point.x, point.y, delta);
            0
        }
        WM_MOUSELEAVE => {
            {
                let mut ui = lock_ui();
                ui.hover = None;
                ui.tracking_leave = false;
            }
            InvalidateRect(hwnd, null_mut(), 0);
            0
        }
        WM_CAPTURECHANGED => {
            lock_ui().dragging = false;
            0
        }
        WM_CLOSE => {
            ShowWindow(hwnd, SW_HIDE);
            0
        }
        WM_DESTROY => {
            clear_fonts();
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

#[cfg(test)]
mod tests {
    use super::{clamp_view, scale, tick_step, MIN_VIEW_SPAN, SECONDS_PER_DAY};

    #[test]
    fn clamps_view_into_range() {
        let max = 7 * SECONDS_PER_DAY;
        assert_eq!(clamp_view(10, 0, max), (MIN_VIEW_SPAN, 0));
        assert_eq!(clamp_view(max * 2, 0, max), (max, 0));
        assert_eq!(clamp_view(3600, max, max), (3600, max - 3600));
        assert_eq!(clamp_view(3600, 600, max), (3600, 600));
    }

    #[test]
    fn picks_readable_tick_steps() {
        assert_eq!(tick_step(SECONDS_PER_DAY * 7, 7), SECONDS_PER_DAY);
        assert_eq!(tick_step(SECONDS_PER_DAY * 30, 7), 4 * SECONDS_PER_DAY);
        assert_eq!(tick_step(4 * 3600, 6), 3600);
        assert_eq!(tick_step(600, 6), 120);
    }

    #[test]
    fn scales_dpi_cleanly() {
        assert_eq!(scale(100, 96), 100);
        assert_eq!(scale(100, 144), 150);
        assert_eq!(scale(100, 192), 200);
    }
}
