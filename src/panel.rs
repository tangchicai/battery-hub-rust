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
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateSolidBrush(color: u32) -> HBRUSH;
    fn CreatePen(style: i32, width: i32, color: u32) -> HPEN;
    fn DeleteObject(object: HGDIOBJ) -> i32;
    fn FillRect(hdc: HDC, rect: *const RECT, brush: HBRUSH) -> i32;
    fn RoundRect(hdc: HDC, left: i32, top: i32, right: i32, bottom: i32, width: i32, height: i32) -> i32;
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
}

const WM_DESTROY: u32 = 0x0002;
const WM_CLOSE: u32 = 0x0010;
const WM_PAINT: u32 = 0x000F;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_GETMINMAXINFO: u32 = 0x0024;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_SIZE: u32 = 0x0005;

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

const COLOR_BG: u32 = rgb(248, 246, 245);
const COLOR_CARD: u32 = rgb(255, 255, 255);
const COLOR_TEXT: u32 = rgb(32, 36, 41);
const COLOR_MUTED: u32 = rgb(112, 120, 130);
const COLOR_GRID: u32 = rgb(227, 231, 236);
const COLOR_ACCENT: u32 = rgb(237, 123, 47);
const COLOR_SELECTED: u32 = rgb(253, 240, 229);

static PANEL: AtomicIsize = AtomicIsize::new(0);
static UI: Mutex<UiState> = Mutex::new(UiState {
    selected: None,
    range_days: 7,
});

struct UiState {
    selected: Option<String>,
    range_days: u32,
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

pub fn create(instance: HINSTANCE) {
    if !panel_hwnd().is_null() {
        return;
    }
    let class_name = wide("BatteryHubRustPanel");
    let class = WNDCLASSW {
        style: 0,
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
    let mut ui = UI.lock().unwrap_or_else(|error| error.into_inner());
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
    UI.lock()
        .map(|ui| ui.range_days)
        .unwrap_or(7)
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
    let hdc = unsafe { GetDC(hwnd) };
    if hdc.is_null() {
        unsafe {
            ValidateRect(hwnd, null_mut());
        }
        return;
    }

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

        draw_chart(
            hdc,
            &layout,
            device.source,
            &state::samples(&selected_id),
            range_days,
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
        ReleaseDC(hwnd, hdc);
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
    range_days: u32,
    font_small: HFONT,
    font_body: HFONT,
) {
    let plot = layout.plot;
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

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let start = now.saturating_sub(u64::from(range_days) * 24 * 60 * 60);
    let visible: Vec<Sample> = samples
        .iter()
        .copied()
        .filter(|sample| sample.at >= start && sample.at <= now.saturating_add(60))
        .collect();

    text(
        hdc,
        font_small,
        COLOR_MUTED,
        plot.left,
        plot.bottom + 9,
        &format!("{} 天前", range_days),
    );
    let now_width = text_width(hdc, font_small, "现在");
    text(
        hdc,
        font_small,
        COLOR_MUTED,
        plot.right - now_width,
        plot.bottom + 9,
        "现在",
    );

    if visible.is_empty() {
        let message = "还没有历史数据，保持程序运行即可开始记录";
        let width = text_width(hdc, font_body, message);
        text(
            hdc,
            font_body,
            COLOR_MUTED,
            plot.left + (plot.right - plot.left - width) / 2,
            plot.top + (plot.bottom - plot.top) / 2 - 8,
            message,
        );
        return;
    }

    let color = source_color(source);
    let mut segments: Vec<Vec<POINT>> = Vec::new();
    let mut current: Vec<POINT> = Vec::new();
    let mut previous_at: Option<u64> = None;
    let duration = now.saturating_sub(start).max(1) as f64;
    let width = (plot.right - plot.left).max(1) as f64;
    let height = (plot.bottom - plot.top).max(1) as f64;

    for sample in &visible {
        if let Some(previous) = previous_at {
            if sample.at.saturating_sub(previous) > 1800 && !current.is_empty() {
                segments.push(std::mem::take(&mut current));
            }
        }
        let x = plot.left + ((sample.at.saturating_sub(start) as f64 / duration) * width) as i32;
        let y = plot.bottom - ((sample.capacity.min(100) as f64 / 100.0) * height) as i32;
        current.push(POINT { x, y });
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
    let average = visible.iter().map(|sample| u32::from(sample.capacity)).sum::<u32>()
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
}

fn point_in(rect: &RECT, x: i32, y: i32) -> bool {
    x >= rect.left && x < rect.right && y >= rect.top && y < rect.bottom
}

fn click(hwnd: HWND, x: i32, y: i32) {
    let mut client = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    unsafe {
        GetClientRect(hwnd, &mut client);
    }
    let layout = layout(&client);
    let devices = state::devices();

    if point_in(&layout.tab7, x, y) || point_in(&layout.tab30, x, y) {
        let days = if point_in(&layout.tab7, x, y) { 7 } else { 30 };
        if let Ok(mut ui) = UI.lock() {
            ui.range_days = days;
        }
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
                if let Ok(mut ui) = UI.lock() {
                    ui.selected = Some(device.id.clone());
                }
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
        WM_CLOSE => {
            ShowWindow(hwnd, SW_HIDE);
            0
        }
        WM_DESTROY => 0,
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
