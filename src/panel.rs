// 原生 Win32 电量面板：设备列表 + 7/30 天曲线，不引入 GUI 框架。
use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;

use crate::device::{Device, Source};
use crate::history::Sample;
use crate::state;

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
#[derive(Clone, Copy)]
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
    fn DefWindowProcW(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT;
    fn GetClientRect(hwnd: HWND, rect: *mut RECT) -> i32;
    fn GetDC(hwnd: HWND) -> HDC;
    fn ReleaseDC(hwnd: HWND, hdc: HDC) -> i32;
    fn InvalidateRect(hwnd: HWND, rect: *const RECT, erase: i32) -> i32;
    fn ValidateRect(hwnd: HWND, rect: *const RECT) -> i32;
    fn ShowWindow(hwnd: HWND, command: i32) -> i32;
    fn IsIconic(hwnd: HWND) -> i32;
    fn SetForegroundWindow(hwnd: HWND) -> i32;
    fn SetCapture(hwnd: HWND) -> HWND;
    fn ReleaseCapture() -> i32;
    fn ScreenToClient(hwnd: HWND, point: *mut POINT) -> i32;
    fn TrackMouseEvent(event: *mut TRACKMOUSEEVENT) -> i32;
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
    fn CreateSolidBrush(color: u32) -> HBRUSH;
    fn CreatePen(style: i32, width: i32, color: u32) -> HPEN;
    fn DeleteObject(object: HGDIOBJ) -> i32;
    fn FillRect(hdc: HDC, rect: *const RECT, brush: HBRUSH) -> i32;
    fn RoundRect(hdc: HDC, left: i32, top: i32, right: i32, bottom: i32, width: i32, height: i32)
        -> i32;
    fn SetBkMode(hdc: HDC, mode: i32) -> i32;
    fn SetTextColor(hdc: HDC, color: u32) -> u32;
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
const WM_CLOSE: u32 = 0x0010;
const WM_PAINT: u32 = 0x000F;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_GETMINMAXINFO: u32 = 0x0024;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_LBUTTONDBLCLK: u32 = 0x0203;
const WM_MOUSEMOVE: u32 = 0x0200;
const WM_MOUSEWHEEL: u32 = 0x020A;
const WM_CAPTURECHANGED: u32 = 0x0215;
const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_SIZE: u32 = 0x0005;

const CS_DBLCLKS: u32 = 0x0008;
const TME_LEAVE: u32 = 0x0000_0002;
const WHEEL_DELTA: i32 = 120;
const SW_HIDE: i32 = 0;
const SW_SHOW: i32 = 5;
const SW_RESTORE: i32 = 9;
const WS_CAPTION: u32 = 0x00C0_0000;
const WS_SYSMENU: u32 = 0x0008_0000;
const WS_MINIMIZEBOX: u32 = 0x0002_0000;
const WS_MAXIMIZEBOX: u32 = 0x0001_0000;
const WS_THICKFRAME: u32 = 0x0004_0000;
const PANEL_MIN_WIDTH: i32 = 780;
const PANEL_MIN_HEIGHT: i32 = 460;
const NULL_PEN: i32 = 8;
const TRANSPARENT: i32 = 1;
const FW_NORMAL: i32 = 400;
const FW_BOLD: i32 = 700;
const DEFAULT_CHARSET: u32 = 1;
const CLEARTYPE_QUALITY: u32 = 5;
const DEFAULT_PITCH: u32 = 0;
const FF_DONTCARE: u32 = 0;

const SECONDS_PER_DAY: u64 = 24 * 60 * 60;
const MIN_VIEW_SPAN: u64 = 600;

const COLOR_BG: u32 = rgb(248, 246, 245);
const COLOR_CARD: u32 = rgb(255, 255, 255);
const COLOR_TEXT: u32 = rgb(32, 36, 41);
const COLOR_MUTED: u32 = rgb(112, 120, 130);
const COLOR_GRID: u32 = rgb(227, 231, 236);
const COLOR_AXIS: u32 = rgb(202, 209, 217);
const COLOR_ACCENT: u32 = rgb(237, 123, 47);
const COLOR_SELECTED: u32 = rgb(253, 240, 229);

static PANEL: AtomicIsize = AtomicIsize::new(0);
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
    /// 明确的整个区间视图（双击复位后进入）。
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

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

const fn rgb(red: u32, green: u32, blue: u32) -> u32 {
    red | (green << 8) | (blue << 16)
}
fn panel_hwnd() -> HWND {
    PANEL.load(Ordering::SeqCst) as HWND
}

fn lock_ui() -> std::sync::MutexGuard<'static, UiState> {
    UI.lock().unwrap_or_else(|error| error.into_inner())
}

pub fn create(instance: HINSTANCE) {
    if !panel_hwnd().is_null() {
        return;
    }
    let class_name = wide("BatteryHubRustPanel");
    let class = WNDCLASSW {
        // 需要 CS_DBLCLKS，双击曲线区域才会收到 WM_LBUTTONDBLCLK。
        style: CS_DBLCLKS,
        lpfn_wnd_proc: Some(panel_proc),
        cb_cls_extra: 0,
        cb_wnd_extra: 0,
        h_instance: instance,
        h_icon: null_mut(),
        h_cursor: null_mut(),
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
            780,
            460,
            null_mut(),
            null_mut(),
            instance,
            null_mut(),
        )
    };
    if !hwnd.is_null() {
        PANEL.store(hwnd as isize, Ordering::SeqCst);
    }
}

pub fn show() {
    let hwnd = panel_hwnd();
    if hwnd.is_null() {
        return;
    }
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
    sidebar: RECT,
    chart: RECT,
    plot: RECT,
    tab7: RECT,
    tab30: RECT,
    row_height: i32,
}

fn layout(client: &RECT) -> Layout {
    let width = client.right.max(700);
    let height = client.bottom.max(420);
    let sidebar = RECT {
        left: 16,
        top: 88,
        right: 226,
        bottom: height - 16,
    };
    let chart = RECT {
        left: 242,
        top: 88,
        right: width - 16,
        bottom: height - 16,
    };
    let tab30 = RECT {
        left: chart.right - 78,
        top: chart.top + 18,
        right: chart.right - 18,
        bottom: chart.top + 48,
    };
    let tab7 = RECT {
        left: tab30.left - 68,
        top: tab30.top,
        right: tab30.left - 6,
        bottom: tab30.bottom,
    };
    let plot = RECT {
        left: chart.left + 42,
        top: chart.top + 108,
        right: chart.right - 22,
        bottom: chart.bottom - 80,
    };
    Layout {
        sidebar,
        chart,
        plot,
        tab7,
        tab30,
        row_height: 52,
    }
}

fn fill_rect(hdc: HDC, rect: &RECT, color: u32) {
    let brush = unsafe { CreateSolidBrush(color) };
    if !brush.is_null() {
        unsafe {
            FillRect(hdc, rect, brush);
            DeleteObject(brush);
        }
    }
}

fn round_rect(hdc: HDC, rect: &RECT, color: u32, radius: i32) {
    let brush = unsafe { CreateSolidBrush(color) };
    if brush.is_null() {
        return;
    }
    unsafe {
        let old_brush = SelectObject(hdc, brush);
        let old_pen = SelectObject(hdc, GetStockObject(NULL_PEN));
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
        DeleteObject(brush);
    }
}

fn line(hdc: HDC, x1: i32, y1: i32, x2: i32, y2: i32, color: u32, width: i32) {
    let pen = unsafe { CreatePen(0, width, color) };
    if pen.is_null() {
        return;
    }
    unsafe {
        let old = SelectObject(hdc, pen);
        MoveToEx(hdc, x1, y1, null_mut());
        LineTo(hdc, x2, y2);
        SelectObject(hdc, old);
        DeleteObject(pen);
    }
}

fn polyline(hdc: HDC, points: &[POINT], color: u32) {
    if points.len() < 2 {
        return;
    }
    let pen = unsafe { CreatePen(0, 2, color) };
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

fn dot(hdc: HDC, x: i32, y: i32, color: u32) {
    let brush = unsafe { CreateSolidBrush(color) };
    if brush.is_null() {
        return;
    }
    unsafe {
        let old_brush = SelectObject(hdc, brush);
        let old_pen = SelectObject(hdc, GetStockObject(NULL_PEN));
        Ellipse(hdc, x - 3, y - 3, x + 3, y + 3);
        SelectObject(hdc, old_brush);
        SelectObject(hdc, old_pen);
        DeleteObject(brush);
    }
}

fn text(hdc: HDC, font: HFONT, color: u32, x: i32, y: i32, value: &str) {
    let data = wide(value);
    unsafe {
        let old = SelectObject(hdc, font);
        SetTextColor(hdc, color);
        SetBkMode(hdc, TRANSPARENT);
        TextOutW(hdc, x, y, data.as_ptr(), data.len() as i32 - 1);
        SelectObject(hdc, old);
    }
}

fn text_width(hdc: HDC, font: HFONT, value: &str) -> i32 {
    let data = wide(value);
    let mut size = SIZE { cx: 0, cy: 0 };
    unsafe {
        let old = SelectObject(hdc, font);
        GetTextExtentPoint32W(hdc, data.as_ptr(), data.len() as i32 - 1, &mut size);
        SelectObject(hdc, old);
    }
    size.cx
}

fn fit_text(hdc: HDC, font: HFONT, value: &str, max_width: i32) -> String {
    if text_width(hdc, font, value) <= max_width {
        return value.to_string();
    }
    let mut result = String::new();
    for ch in value.chars() {
        let mut candidate = result.clone();
        candidate.push(ch);
        candidate.push('…');
        if text_width(hdc, font, &candidate) > max_width {
            break;
        }
        result.push(ch);
    }
    result.push('…');
    result
}

fn source_color(source: Source) -> u32 {
    match source {
        Source::Bluetooth => rgb(47, 128, 237),
        Source::Atk => rgb(242, 153, 74),
        Source::Xbox => rgb(39, 174, 96),
    }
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
        if SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) == 0 {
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
    let mut client = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    unsafe {
        GetClientRect(hwnd, &mut client);
    }
    if client.right <= 0 || client.bottom <= 0 {
        unsafe {
            ValidateRect(hwnd, null_mut());
        }
        return;
    }
    let win_dc = unsafe { GetDC(hwnd) };
    if win_dc.is_null() {
        unsafe {
            ValidateRect(hwnd, null_mut());
        }
        return;
    }

    // 双缓冲：整屏先画在内存位图上，最后一次 BitBlt 送到窗口。
    // 没有这一层时，鼠标每次移动触发的重绘会先露出背景再画内容，看起来就是一直闪。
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

    let font_title = unsafe {
        CreateFontW(
            -26,
            0,
            0,
            0,
            FW_BOLD,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            0,
            0,
            CLEARTYPE_QUALITY,
            DEFAULT_PITCH | FF_DONTCARE,
            wide("Microsoft YaHei").as_ptr(),
        )
    };
    let font_big = unsafe {
        CreateFontW(
            -38,
            0,
            0,
            0,
            FW_BOLD,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            0,
            0,
            CLEARTYPE_QUALITY,
            DEFAULT_PITCH | FF_DONTCARE,
            wide("Microsoft YaHei").as_ptr(),
        )
    };
    let font_body = unsafe {
        CreateFontW(
            -15,
            0,
            0,
            0,
            FW_NORMAL,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            0,
            0,
            CLEARTYPE_QUALITY,
            DEFAULT_PITCH | FF_DONTCARE,
            wide("Microsoft YaHei").as_ptr(),
        )
    };
    let font_bold = unsafe {
        CreateFontW(
            -15,
            0,
            0,
            0,
            FW_BOLD,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            0,
            0,
            CLEARTYPE_QUALITY,
            DEFAULT_PITCH | FF_DONTCARE,
            wide("Microsoft YaHei").as_ptr(),
        )
    };
    let font_small = unsafe {
        CreateFontW(
            -12,
            0,
            0,
            0,
            FW_NORMAL,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            0,
            0,
            CLEARTYPE_QUALITY,
            DEFAULT_PITCH | FF_DONTCARE,
            wide("Microsoft YaHei").as_ptr(),
        )
    };

    fill_rect(hdc, &client, COLOR_BG);
    let layout = layout(&client);
    let devices = state::devices();
    let selected = selected_device(&devices);
    let range_days = selected_range();

    text(hdc, font_title, COLOR_TEXT, 20, 10, "Battery Hub");
    text(hdc, font_body, COLOR_MUTED, 20, 42, "电量历史与趋势");
    let status = "60 秒采样 · 30 天保留";
    let status_width = text_width(hdc, font_small, status);
    text(
        hdc,
        font_small,
        COLOR_MUTED,
        client.right - status_width - 20,
        16,
        status,
    );

    text(hdc, font_bold, COLOR_MUTED, 20, 68, "设备");
    if devices.is_empty() {
        text(hdc, font_body, COLOR_MUTED, 20, 98, "未发现设备");
    } else {
        for (index, device) in devices.iter().take(6).enumerate() {
            let top = layout.sidebar.top + index as i32 * layout.row_height;
            let row = RECT {
                left: layout.sidebar.left,
                top,
                right: layout.sidebar.right,
                bottom: top + layout.row_height - 8,
            };
            let is_selected = selected.as_deref() == Some(device.id.as_str());
            round_rect(
                hdc,
                &row,
                if is_selected { COLOR_SELECTED } else { COLOR_CARD },
                10,
            );
            fill_rect(
                hdc,
                &RECT {
                    left: row.left + 8,
                    top: row.top + 12,
                    right: row.left + 12,
                    bottom: row.bottom - 12,
                },
                if device.connected {
                    source_color(device.source)
                } else {
                    COLOR_GRID
                },
            );
            let name_width = row.right - row.left - 78;
            let name = fit_text(hdc, font_bold, &device.name, name_width);
            text(
                hdc,
                font_bold,
                if device.connected {
                    COLOR_TEXT
                } else {
                    COLOR_MUTED
                },
                row.left + 22,
                row.top + 7,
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
                    source_color(device.source)
                } else {
                    COLOR_MUTED
                },
                row.right - percent_width - 12,
                row.top + 7,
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
                COLOR_MUTED,
                row.left + 22,
                row.top + 27,
                &detail,
            );
        }
    }

    round_rect(hdc, &layout.chart, COLOR_CARD, 14);

    if let Some(selected_id) = selected {
        let Some(device) = devices.iter().find(|device| device.id == selected_id) else {
            cleanup_fonts(font_title, font_big, font_body, font_bold, font_small);
            unsafe {
                ReleaseDC(hwnd, hdc);
                ValidateRect(hwnd, null_mut());
            }
            return;
        };
        let heading = fit_text(
            hdc,
            font_title,
            &device.name,
            (layout.tab7.left - (layout.chart.left + 24) - 12).max(100),
        );
        text(
            hdc,
            font_title,
            COLOR_TEXT,
            layout.chart.left + 24,
            layout.chart.top + 18,
            &heading,
        );
        let accent = if device.connected && device.has_reading {
            source_color(device.source)
        } else {
            COLOR_MUTED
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
            layout.chart.left + 24,
            layout.chart.top + 50,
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
            layout.chart.left + 24 + percent_width + 14,
            layout.chart.top + 72,
            &detail,
        );

        draw_range_tab(
            hdc,
            &layout.tab7,
            "近 7 天",
            range_days == 7,
            font_small,
        );
        draw_range_tab(
            hdc,
            &layout.tab30,
            "近 30 天",
            range_days == 30,
            font_small,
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
        );
    } else {
        text(
            hdc,
            font_title,
            COLOR_TEXT,
            layout.chart.left + 24,
            layout.chart.top + 18,
            "电量历史",
        );
        text(
            hdc,
            font_body,
            COLOR_MUTED,
            layout.chart.left + 24,
            layout.chart.top + 62,
            "接入设备后会自动记录，每 60 秒一个点",
        );
    }

    cleanup_fonts(font_title, font_big, font_body, font_bold, font_small);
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
            DeleteDC(mem_dc);
        }
        ReleaseDC(hwnd, win_dc);
        ValidateRect(hwnd, null_mut());
    }
}

fn cleanup_fonts(title: HFONT, big: HFONT, body: HFONT, bold: HFONT, small: HFONT) {
    unsafe {
        for font in [title, big, body, bold, small] {
            if !font.is_null() {
                DeleteObject(font);
            }
        }
    }
}

fn draw_range_tab(hdc: HDC, rect: &RECT, label: &str, active: bool, font: HFONT) {
    round_rect(
        hdc,
        rect,
        if active {
            COLOR_ACCENT
        } else {
            rgb(243, 244, 246)
        },
        8,
    );
    let width = text_width(hdc, font, label);
    let x = rect.left + ((rect.right - rect.left - width) / 2);
    let y = rect.top + ((rect.bottom - rect.top - 15) / 2);
    text(
        hdc,
        font,
        if active { COLOR_CARD } else { COLOR_MUTED },
        x,
        y,
        label,
    );
}

fn draw_chart(
    hdc: HDC,
    layout: &Layout,
    source: Source,
    samples: &[Sample],
    view: (u64, u64),
    hover: Option<POINT>,
    font_small: HFONT,
    font_body: HFONT,
) {
    let plot = layout.plot;
    let start = view.0.max(1);
    let end = view.1.max(start + 1);
    let now = now_secs();

    fill_rect(hdc, &plot, rgb(251, 252, 253));
    for step in 0..=4 {
        let y = plot.top + (plot.bottom - plot.top) * step / 4;
        line(hdc, plot.left, y, plot.right, y, COLOR_GRID, 1);
        let label = format!("{}", 100 - step * 25);
        let width = text_width(hdc, font_small, &label);
        text(
            hdc,
            font_small,
            COLOR_MUTED,
            plot.left - width - 10,
            y - 7,
            &label,
        );
    }
    line(hdc, plot.left, plot.bottom, plot.right, plot.bottom, COLOR_GRID, 1);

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

    // 两端显示真实时间，替代原来的“7 天前 / 现在”。区间不足一天时只显示时分，
    // 把横轴空间留给刻度。
    let with_date = end.saturating_sub(start) >= SECONDS_PER_DAY || !same_local_day(start, end);
    let left_label = format_datetime(start, with_date);
    text(
        hdc,
        font_small,
        COLOR_MUTED,
        plot.left,
        plot.bottom + 9,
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
        COLOR_MUTED,
        plot.right - right_width,
        plot.bottom + 9,
        &right_label,
    );

    // 中间刻度按本地时间对齐，缩放后仍然可读。
    let max_ticks = (((plot.right - plot.left) / 70).max(2)) as usize;
    let mut occupied = plot.left + text_width(hdc, font_small, &left_label) + 14;
    let right_edge = plot.right - right_width - 14;
    for (at, label) in build_ticks(start, end, max_ticks) {
        let x = x_of(at);
        let width = text_width(hdc, font_small, &label);
        let label_left = x - width / 2;
        if label_left < occupied || label_left + width > right_edge {
            continue;
        }
        line(hdc, x, plot.bottom, x, plot.bottom + 4, COLOR_AXIS, 1);
        text(
            hdc,
            font_small,
            COLOR_MUTED,
            label_left,
            plot.bottom + 9,
            &label,
        );
        occupied = label_left + width + 14;
    }

    let visible: Vec<Sample> = samples
        .iter()
        .copied()
        .filter(|sample| sample.at >= start && sample.at <= end.saturating_add(60))
        .collect();

    // 统计文字占用的右边界，画提示时用来避让。
    let mut stats_right = layout.chart.left + 24;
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
            COLOR_MUTED,
            plot.left + (plot.right - plot.left - width) / 2,
            plot.top + (plot.bottom - plot.top) / 2 - 8,
            message,
        );
    } else {
        let color = source_color(source);
        let mut segments: Vec<Vec<POINT>> = Vec::new();
        let mut current: Vec<POINT> = Vec::new();
        let mut previous_at: Option<u64> = None;
        for sample in &visible {
            if let Some(previous) = previous_at {
                if sample.at.saturating_sub(previous) > 1800 && !current.is_empty() {
                    segments.push(std::mem::take(&mut current));
                }
            }
            current.push(POINT {
                x: x_of(sample.at),
                y: y_of(sample.capacity),
            });
            previous_at = Some(sample.at);
        }
        if !current.is_empty() {
            segments.push(current);
        }
        for segment in &segments {
            if segment.len() == 1 {
                dot(hdc, segment[0].x, segment[0].y, color);
            } else {
                polyline(hdc, segment, color);
            }
        }

        let minimum = visible.iter().map(|sample| sample.capacity).min().unwrap_or(0);
        let maximum = visible.iter().map(|sample| sample.capacity).max().unwrap_or(0);
        let average = visible
            .iter()
            .map(|sample| u32::from(sample.capacity))
            .sum::<u32>()
            / visible.len().max(1) as u32;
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
            COLOR_MUTED,
            layout.chart.left + 24,
            layout.chart.bottom - 32,
            &stats,
        );
        stats_right = layout.chart.left + 24 + text_width(hdc, font_small, &stats);

        if let Some(point) = hover {
            if point_in(&plot, point.x, point.y) {
                let mut nearest: Option<(i32, Sample)> = None;
                for sample in &visible {
                    let distance = (x_of(sample.at) - point.x).abs();
                    if nearest.as_ref().map_or(true, |(best, _)| distance < *best) {
                        nearest = Some((distance, *sample));
                    }
                }
                if let Some((distance, sample)) = nearest {
                    if distance <= 60 {
                        let x = x_of(sample.at);
                        let y = y_of(sample.capacity);
                        line(hdc, x, plot.top, x, plot.bottom, COLOR_AXIS, 1);
                        dot(hdc, x, y, color);
                        let label =
                            format!("{}  {}%", format_datetime(sample.at, true), sample.capacity);
                        let box_width = text_width(hdc, font_small, &label) + 18;
                        let box_height = 24;
                        let mut box_left = x + 12;
                        if box_left + box_width > plot.right {
                            box_left = x - box_width - 12;
                        }
                        if box_left < plot.left {
                            box_left = plot.left + 4;
                        }
                        let box_top = plot.top + 10;
                        let box_rect = RECT {
                            left: box_left,
                            top: box_top,
                            right: box_left + box_width,
                            bottom: box_top + box_height,
                        };
                        round_rect(hdc, &box_rect, COLOR_TEXT, 8);
                        text(
                            hdc,
                            font_small,
                            COLOR_CARD,
                            box_left + 9,
                            box_top + 5,
                            &label,
                        );
                    }
                }
            }
        }
    }

    // 空间够才画操作提示，避免和左侧统计文字打架。
    for hint in ["滚轮缩放 · 拖动平移 · 双击复位", "滚轮缩放 · 双击复位"] {
        let hint_width = text_width(hdc, font_small, hint);
        let left = layout.chart.right - 24 - hint_width;
        if left > stats_right + 16 {
            text(
                hdc,
                font_small,
                COLOR_MUTED,
                left,
                layout.chart.bottom - 32,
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
    let mut client = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    unsafe {
        GetClientRect(hwnd, &mut client);
    }
    (layout(&client), client.right > 0)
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
            // 同一格（4px）内的抖动不会改变准线落在哪个采样点，没必要重绘。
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
            cb_size: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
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
        if index < 6 {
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
        WM_GETMINMAXINFO => {
            if lparam != 0 {
                let info = &mut *(lparam as *mut MINMAXINFO);
                info.min_track_size.x = PANEL_MIN_WIDTH;
                info.min_track_size.y = PANEL_MIN_HEIGHT;
            }
            0
        }
        WM_LBUTTONDOWN => {
            // GET_X_LPARAM / GET_Y_LPARAM 语义：按有符号 16 位扩展，
            // 多显示器负坐标时才不会取错位置。
            let x = (lparam as u16) as i16 as i32;
            let y = ((lparam >> 16) as u16) as i16 as i32;
            click(hwnd, x, y);
            0
        }
        WM_LBUTTONUP => {
            {
                let mut ui = lock_ui();
                ui.dragging = false;
            }
            unsafe {
                ReleaseCapture();
            }
            0
        }
        WM_LBUTTONDBLCLK => {
            let x = (lparam as u16) as i16 as i32;
            let y = ((lparam >> 16) as u16) as i16 as i32;
            let (layout, _) = plot_layout(hwnd);
            if point_in(&layout.plot, x, y) {
                let mut ui = lock_ui();
                // 复位回到默认的“贴合数据”视图；要看整个区间用滚轮缩小即可。
                ui.view = ViewMode::Auto;
                ui.dragging = false;
                drop(ui);
                unsafe {
                    InvalidateRect(hwnd, null_mut(), 0);
                }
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
            unsafe {
                ScreenToClient(hwnd, &mut point);
            }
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
        WM_DESTROY => 0,
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

#[cfg(test)]
mod tests {
    use super::{clamp_view, tick_step, MIN_VIEW_SPAN, SECONDS_PER_DAY};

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
}