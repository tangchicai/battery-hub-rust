// 原生 Win32 任务栏电量条：挂载在 Shell_TrayWnd 下的 WS_CHILD | WS_EX_LAYERED 透明子窗口，
// 使用 32 位预乘 Alpha + 灰度抗锯齿渲染（零第三方依赖），自动避让 TrayNotifyWnd 与 Argus 等同级组件。
use std::ffi::c_void;
use std::fs;
use std::mem::size_of;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Mutex;

use crate::device::{Device, Source};
use crate::panel;
use crate::state;
use crate::win::{self, wide, HWND};

type HINSTANCE = *mut c_void;
type HDC = *mut c_void;
type HBITMAP = *mut c_void;
type HFONT = *mut c_void;
type HGDIOBJ = *mut c_void;
type ATOM = u16;
type WPARAM = usize;
type LPARAM = isize;
type LRESULT = isize;

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct RECT {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct POINT {
    x: i32,
    y: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SIZE {
    cx: i32,
    cy: i32,
}

#[repr(C)]
struct BLENDFUNCTION {
    blend_op: u8,
    blend_flags: u8,
    source_constant_alpha: u8,
    alpha_format: u8,
}

#[repr(C)]
struct BITMAPINFOHEADER {
    bi_size: u32,
    bi_width: i32,
    bi_height: i32,
    bi_planes: u16,
    bi_bit_count: u16,
    bi_compression: u32,
    bi_size_image: u32,
    bi_x_pels_per_meter: i32,
    bi_y_pels_per_meter: i32,
    bi_clr_used: u32,
    bi_clr_important: u32,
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
    hbr_background: HGDIOBJ,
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
    fn IsWindow(hwnd: HWND) -> i32;
    fn IsWindowVisible(hwnd: HWND) -> i32;
    fn GetParent(hwnd: HWND) -> HWND;
    fn SetParent(child: HWND, new_parent: HWND) -> HWND;
    fn SetWindowLongPtrW(hwnd: HWND, index: i32, new_long: isize) -> isize;
    fn FindWindowW(class_name: *const u16, window_name: *const u16) -> HWND;
    fn FindWindowExW(parent: HWND, after: HWND, class_name: *const u16, window_name: *const u16)
        -> HWND;
    fn EnumChildWindows(
        parent: HWND,
        cb: unsafe extern "system" fn(HWND, LPARAM) -> i32,
        lparam: LPARAM,
    ) -> i32;
    fn GetClassNameW(hwnd: HWND, buf: *mut u16, max: i32) -> i32;
    fn GetWindowRect(hwnd: HWND, rect: *mut RECT) -> i32;
    fn SetWindowPos(
        hwnd: HWND,
        insert_after: HWND,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> i32;
    fn ShowWindow(hwnd: HWND, cmd: i32) -> i32;
    fn GetDC(hwnd: HWND) -> HDC;
    fn ReleaseDC(hwnd: HWND, hdc: HDC) -> i32;
    fn UpdateLayeredWindow(
        hwnd: HWND,
        hdc_dst: HDC,
        ppt_dst: *const POINT,
        psize: *const SIZE,
        hdc_src: HDC,
        ppt_src: *const POINT,
        cr_key: u32,
        pblend: *const BLENDFUNCTION,
        dw_flags: u32,
    ) -> i32;
    fn DefWindowProcW(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT;
    fn LoadCursorW(instance: HINSTANCE, cursor_name: *const u16) -> HGDIOBJ;
    fn TrackMouseEvent(event: *mut TRACKMOUSEEVENT) -> i32;
    fn PostMessageW(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> i32;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateCompatibleDC(hdc: HDC) -> HDC;
    fn DeleteDC(hdc: HDC) -> i32;
    fn CreateDIBSection(
        hdc: HDC,
        pbmi: *const BITMAPINFOHEADER,
        usage: u32,
        bits: *mut *mut c_void,
        section: *mut c_void,
        offset: u32,
    ) -> HBITMAP;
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
    fn SelectObject(hdc: HDC, obj: HGDIOBJ) -> HGDIOBJ;
    fn DeleteObject(obj: HGDIOBJ) -> i32;
    fn SetBkMode(hdc: HDC, mode: i32) -> i32;
    fn SetTextColor(hdc: HDC, color: u32) -> u32;
    fn TextOutW(hdc: HDC, x: i32, y: i32, text: *const u16, len: i32) -> i32;
    fn GetTextExtentPoint32W(hdc: HDC, text: *const u16, len: i32, size: *mut SIZE) -> i32;
}

const WS_POPUP: u32 = 0x8000_0000;
const WS_CHILD: u32 = 0x4000_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const WS_CLIPSIBLINGS: u32 = 0x0400_0000;
const WS_EX_NOPARENTNOTIFY: u32 = 0x0000_0004;
const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
const WS_EX_LAYERED: u32 = 0x0008_0000;
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
const GWL_STYLE: i32 = -16;
const GWL_EXSTYLE: i32 = -20;

const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_SHOWWINDOW: u32 = 0x0040;
const SW_HIDE: i32 = 0;

const ULW_ALPHA: u32 = 0x0000_0002;
const AC_SRC_OVER: u8 = 0x00;
const AC_SRC_ALPHA: u8 = 0x01;

const WM_MOUSEMOVE: u32 = 0x0200;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_RBUTTONUP: u32 = 0x0205;
const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_DESTROY: u32 = 0x0002;

const TME_LEAVE: u32 = 0x0000_0002;
const IDC_HAND: usize = 32649;
const TRANSPARENT: i32 = 1;
const DEFAULT_CHARSET: u32 = 1;
const ANTIALIASED_QUALITY: u32 = 4;
const FW_NORMAL: i32 = 400;
const FW_MEDIUM: i32 = 500;

const CLASS_NAME: &str = "BatteryHubRustTaskbar";

static INSTANCE: AtomicIsize = AtomicIsize::new(0);
static OWNER_HWND: AtomicIsize = AtomicIsize::new(0);
static MENU_MSG: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static BAR_HWND: AtomicIsize = AtomicIsize::new(0);
static CLASS_REGISTERED: AtomicBool = AtomicBool::new(false);
static ENABLED: AtomicBool = AtomicBool::new(true);
static HOVERED: AtomicBool = AtomicBool::new(false);
static TRACKING: AtomicBool = AtomicBool::new(false);
static LAST_BOUNDS: Mutex<Option<RECT>> = Mutex::new(None);

#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    label: String,
    value: String,
    label_rgb: (u8, u8, u8),
    value_rgb: (u8, u8, u8),
}

fn scale(px: i32, dpi: i32) -> i32 {
    (px * dpi + 48) / 96
}

fn config_path() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("BatteryHubRust").join("taskbar.cfg")
}

fn load_enabled() -> bool {
    match fs::read_to_string(config_path()) {
        Ok(text) => text.trim() != "0",
        Err(_) => true,
    }
}

fn save_enabled(enabled: bool) {
    let path = config_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(path, if enabled { "1" } else { "0" });
}

pub fn is_enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

pub fn init(instance: HINSTANCE, owner_hwnd: HWND, menu_msg: u32) {
    INSTANCE.store(instance as isize, Ordering::SeqCst);
    OWNER_HWND.store(owner_hwnd as isize, Ordering::SeqCst);
    MENU_MSG.store(menu_msg, Ordering::SeqCst);
    let enabled = load_enabled();
    ENABLED.store(enabled, Ordering::SeqCst);
    if enabled {
        attach();
        refresh(true);
    }
}

pub fn set_enabled(enabled: bool) {
    ENABLED.store(enabled, Ordering::SeqCst);
    save_enabled(enabled);
    if enabled {
        attach();
        refresh(true);
    } else {
        let hwnd = BAR_HWND.load(Ordering::SeqCst) as HWND;
        if !hwnd.is_null() {
            unsafe { ShowWindow(hwnd, SW_HIDE) };
        }
        *LAST_BOUNDS.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

pub fn reattach() {
    destroy();
    if is_enabled() {
        attach();
        refresh(true);
    }
}

pub fn destroy() {
    let hwnd = BAR_HWND.swap(0, Ordering::SeqCst) as HWND;
    if !hwnd.is_null() {
        unsafe { DestroyWindow(hwnd) };
    }
    HOVERED.store(false, Ordering::Relaxed);
    TRACKING.store(false, Ordering::Relaxed);
    *LAST_BOUNDS.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

fn find_shell_tray() -> HWND {
    unsafe { FindWindowW(wide("Shell_TrayWnd").as_ptr(), null()) }
}

fn attach() {
    let tray = find_shell_tray();
    if tray.is_null() {
        return;
    }
    let existing = BAR_HWND.load(Ordering::SeqCst) as HWND;
    if !existing.is_null() {
        unsafe {
            if IsWindow(existing) != 0 && GetParent(existing) == tray {
                return;
            }
            DestroyWindow(existing);
        }
        BAR_HWND.store(0, Ordering::SeqCst);
    }

    let instance = INSTANCE.load(Ordering::SeqCst) as HINSTANCE;
    let class_name = wide(CLASS_NAME);
    if !CLASS_REGISTERED.swap(true, Ordering::SeqCst) {
        let class = WNDCLASSW {
            style: 0,
            lpfn_wnd_proc: Some(bar_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: instance,
            h_icon: null_mut(),
            h_cursor: unsafe { LoadCursorW(null_mut(), IDC_HAND as *const u16) },
            hbr_background: null_mut(),
            lpsz_menu_name: null_mut(),
            lpsz_class_name: class_name.as_ptr(),
        };
        if unsafe { RegisterClassW(&class) } == 0 {
            CLASS_REGISTERED.store(false, Ordering::SeqCst);
            return;
        }
    }

    // 跨进程挂载到 explorer.exe 的 Shell_TrayWnd 必须先以 WS_POPUP 创建，再 SetParent 并切为 WS_CHILD。
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class_name.as_ptr(),
            null(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            null_mut(),
            null_mut(),
            instance,
            null_mut(),
        )
    };
    if !hwnd.is_null() {
        unsafe {
            SetParent(hwnd, tray);
            SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS) as isize);
            SetWindowLongPtrW(
                hwnd,
                GWL_EXSTYLE,
                (WS_EX_LAYERED | WS_EX_NOPARENTNOTIFY) as isize,
            );
        }
        BAR_HWND.store(hwnd as isize, Ordering::SeqCst);
    }
}

struct SiblingScan {
    self_hwnd: HWND,
    tray_rect: RECT,
    notify_left: i32,
    rebar_right: i32,
    leftmost_widget: i32,
}

unsafe extern "system" fn enum_tray_children(hwnd: HWND, lparam: LPARAM) -> i32 {
    let scan = &mut *(lparam as *mut SiblingScan);
    if hwnd == scan.self_hwnd || IsWindowVisible(hwnd) == 0 {
        return 1;
    }
    let mut cls_buf = [0u16; 96];
    let len = GetClassNameW(hwnd, cls_buf.as_mut_ptr(), cls_buf.len() as i32);
    if len <= 0 {
        return 1;
    }
    let cls = String::from_utf16_lossy(&cls_buf[..len as usize]);
    let mut rect = RECT::default();
    if GetWindowRect(hwnd, &mut rect) == 0 {
        return 1;
    }
    let w = rect.right - rect.left;
    let h = rect.bottom - rect.top;
    if w <= 0 || h <= 0 {
        return 1;
    }

    if cls == "TrayNotifyWnd" {
        scan.notify_left = rect.left;
        return 1;
    }
    if cls == "ReBarWindow32" || cls == "MSTaskSwWClass" {
        if rect.right > scan.rebar_right && rect.right < scan.notify_left {
            scan.rebar_right = rect.right;
        }
        return 1;
    }
    // 跳过 Windows 系统自身子窗口，只避让停靠在托盘左侧的第三方监控条（如 ArgusTaskbarMonitor）。
    if cls.starts_with("Windows.UI.")
        || matches!(
            cls.as_str(),
            "Start" | "TrayDummySearchControl" | "MSTaskListWClass" | "TrayShowDesktopButtonWClass"
        )
    {
        return 1;
    }

    let tray_w = scan.tray_rect.right - scan.tray_rect.left;
    if w < tray_w / 2 && rect.right <= scan.notify_left + 16 && rect.left >= scan.tray_rect.left {
        if rect.left < scan.leftmost_widget {
            scan.leftmost_widget = rect.left;
        }
    }
    1
}

/// 精简设备名称，让任务栏宽度紧凑清晰。
fn short_label(name: &str, source: Source) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return source.label().to_string();
    }
    if source == Source::Xbox {
        if let Some(num) = trimmed.chars().rev().find(|c| c.is_ascii_digit()) {
            return if num == '1' {
                "Xbox".to_string()
            } else {
                format!("Xbox{num}")
            };
        }
        return "Xbox".to_string();
    }
    let mut cleaned = trimmed.to_string();
    for suffix in [
        " Wireless Mouse",
        " Gaming Mouse",
        " Wireless Keyboard",
        " Keyboard",
        " Mouse",
        " 鼠标",
        " 键盘",
        " 耳机",
        " 控制器",
    ] {
        if let Some(stripped) = cleaned.strip_suffix(suffix) {
            if !stripped.trim().is_empty() {
                cleaned = stripped.trim().to_string();
                break;
            }
        }
    }
    // 控制最多 6~7 个半角宽度单位，按词截断避免出现半截单词。
    let mut out = String::new();
    let mut units = 0usize;
    let words: Vec<&str> = cleaned.split_whitespace().collect();
    if words.len() > 1 {
        for word in words {
            let w_units: usize = word.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum();
            let sep = usize::from(!out.is_empty());
            if units + sep + w_units <= 7 {
                if sep > 0 {
                    out.push(' ');
                }
                out.push_str(word);
                units += sep + w_units;
            } else {
                break;
            }
        }
    }
    if out.is_empty() {
        for ch in cleaned.chars() {
            let w = if ch.is_ascii() { 1 } else { 2 };
            if units + w > 7 {
                break;
            }
            out.push(ch);
            units += w;
        }
    }
    if out.is_empty() {
        source.label().to_string()
    } else {
        out.trim().to_string()
    }
}

fn source_rgb(source: Source, dark: bool) -> (u8, u8, u8) {
    match (source, dark) {
        (Source::Bluetooth, true) => (76, 194, 255),
        (Source::Bluetooth, false) => (22, 108, 214),
        (Source::Atk, true) => (255, 178, 92),
        (Source::Atk, false) => (206, 104, 18),
        (Source::Logitech, true) => (108, 224, 216),
        (Source::Logitech, false) => (0, 134, 162),
        (Source::Qmk, true) => (180, 146, 255),
        (Source::Qmk, false) => (112, 68, 212),
        (Source::Xbox, true) => (86, 218, 136),
        (Source::Xbox, false) => (24, 142, 74),
    }
}

fn value_rgb(device: &Device, dark: bool) -> (u8, u8, u8) {
    if !device.connected || !device.has_reading {
        return if dark { (148, 156, 168) } else { (110, 118, 128) };
    }
    if device.capacity <= 15 {
        return if dark { (255, 108, 108) } else { (208, 42, 42) };
    }
    if device.capacity <= 25 {
        return if dark { (255, 188, 88) } else { (202, 112, 12) };
    }
    if dark { (246, 248, 252) } else { (24, 28, 34) }
}

fn build_entries(devices: &[Device], dark: bool) -> Vec<Entry> {
    let mut picked: Vec<&Device> = devices
        .iter()
        .filter(|d| d.connected && d.has_reading)
        .take(4)
        .collect();
    if picked.is_empty() {
        picked = devices.iter().take(2).collect();
    }
    if picked.is_empty() {
        return vec![Entry {
            label: "电池".to_string(),
            value: "--".to_string(),
            label_rgb: if dark { (128, 206, 255) } else { (32, 110, 204) },
            value_rgb: if dark { (160, 168, 178) } else { (110, 118, 128) },
        }];
    }
    picked
        .into_iter()
        .map(|d| Entry {
            label: short_label(&d.name, d.source),
            value: if d.has_reading {
                format!("{}%", d.capacity)
            } else {
                "--".to_string()
            },
            label_rgb: if d.connected {
                source_rgb(d.source, dark)
            } else if dark {
                (148, 156, 168)
            } else {
                (118, 126, 136)
            },
            value_rgb: value_rgb(d, dark),
        })
        .collect()
}

fn create_dib(hdc: HDC, width: i32, height: i32) -> Option<(HBITMAP, *mut u32)> {
    let header = BITMAPINFOHEADER {
        bi_size: size_of::<BITMAPINFOHEADER>() as u32,
        bi_width: width,
        bi_height: -height, // top-down
        bi_planes: 1,
        bi_bit_count: 32,
        bi_compression: 0,
        bi_size_image: 0,
        bi_x_pels_per_meter: 0,
        bi_y_pels_per_meter: 0,
        bi_clr_used: 0,
        bi_clr_important: 0,
    };
    let mut bits: *mut c_void = null_mut();
    let bmp = unsafe { CreateDIBSection(hdc, &header, 0, &mut bits, null_mut(), 0) };
    if bmp.is_null() || bits.is_null() {
        return None;
    }
    Some((bmp, bits as *mut u32))
}

/// 将 32 位预乘 Alpha 像素按 src-over 合成到目标像素。
#[inline]
fn blend_over(dst: u32, r: u8, g: u8, b: u8, a: u8) -> u32 {
    if a == 0 {
        return dst;
    }
    let sa = u32::from(a);
    let sr = (u32::from(r) * sa + 127) / 255;
    let sg = (u32::from(g) * sa + 127) / 255;
    let sb = (u32::from(b) * sa + 127) / 255;
    if a == 255 || dst == 0 {
        return (sa << 24) | (sr << 16) | (sg << 8) | sb;
    }
    let inv = 255 - sa;
    let da = (dst >> 24) & 0xFF;
    let dr = (dst >> 16) & 0xFF;
    let dg = (dst >> 8) & 0xFF;
    let db = dst & 0xFF;
    let oa = (sa + (da * inv + 127) / 255).min(255);
    let or = (sr + (dr * inv + 127) / 255).min(255);
    let og = (sg + (dg * inv + 127) / 255).min(255);
    let ob = (sb + (db * inv + 127) / 255).min(255);
    (oa << 24) | (or << 16) | (og << 8) | ob
}

fn fill_hover_pill(pixels: &mut [u32], width: i32, height: i32, dark: bool, dpi: i32) {
    let pad_x = scale(2, dpi);
    let pad_y = scale(4, dpi);
    let x0 = pad_x;
    let y0 = pad_y;
    let x1 = (width - pad_x).max(x0);
    let y1 = (height - pad_y).max(y0);
    let r = scale(4, dpi).max(2);
    let (cr, cg, cb, ca) = if dark {
        (255u8, 255u8, 255u8, 20u8)
    } else {
        (0u8, 0u8, 0u8, 16u8)
    };
    for y in y0..y1 {
        for x in x0..x1 {
            let dx = if x < x0 + r {
                (x0 + r) - x
            } else if x >= x1 - r {
                x - (x1 - r - 1)
            } else {
                0
            };
            let dy = if y < y0 + r {
                (y0 + r) - y
            } else if y >= y1 - r {
                y - (y1 - r - 1)
            } else {
                0
            };
            if dx * dx + dy * dy <= r * r {
                let idx = (y * width + x) as usize;
                pixels[idx] = blend_over(pixels[idx], cr, cg, cb, ca);
            }
        }
    }
}

/// 在黑色抗锯齿暂存位图上绘制白色文字，再把灰度覆盖值转为预乘 Alpha 合成到目标位图。
#[allow(clippy::too_many_arguments)]
fn draw_aa_text(
    dst: &mut [u32],
    dst_w: i32,
    dst_h: i32,
    scratch_dc: HDC,
    scratch_pixels: &mut [u32],
    font: HFONT,
    x: i32,
    y: i32,
    text: &str,
    rgb: (u8, u8, u8),
) {
    scratch_pixels.fill(0);
    let units: Vec<u16> = text.encode_utf16().collect();
    if units.is_empty() {
        return;
    }
    unsafe {
        let old = SelectObject(scratch_dc, font);
        SetBkMode(scratch_dc, TRANSPARENT);
        SetTextColor(scratch_dc, 0x00FF_FFFF);
        TextOutW(scratch_dc, x, y, units.as_ptr(), units.len() as i32);
        SelectObject(scratch_dc, old);
    }
    let total = (dst_w * dst_h) as usize;
    for i in 0..total {
        // 灰度抗锯齿通道在 G 字节；做轻微亮度补偿避免深色玻璃上细笔画偏淡。
        let cov = ((scratch_pixels[i] >> 8) & 0xFF) as u16;
        if cov == 0 {
            continue;
        }
        let alpha = (cov + ((255 - cov) * cov) / 765).min(255) as u8;
        dst[i] = blend_over(dst[i], rgb.0, rgb.1, rgb.2, alpha);
    }
}

fn measure_text(hdc: HDC, font: HFONT, text: &str) -> SIZE {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut size = SIZE::default();
    if !units.is_empty() {
        unsafe {
            let old = SelectObject(hdc, font);
            GetTextExtentPoint32W(hdc, units.as_ptr(), units.len() as i32, &mut size);
            SelectObject(hdc, old);
        }
    }
    size
}

fn create_bar_font(dpi: i32, weight: i32) -> HFONT {
    let face = wide("Microsoft YaHei UI");
    unsafe {
        CreateFontW(
            -scale(14, dpi),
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
            ANTIALIASED_QUALITY,
            0,
            face.as_ptr(),
        )
    }
}

/// 刷新任务栏电量条位置与内容。`force_redraw = false` 时仅在位置变动时更新。
pub fn refresh(force_redraw: bool) {
    if !is_enabled() {
        return;
    }
    let tray = find_shell_tray();
    if tray.is_null() {
        return;
    }
    let mut hwnd = BAR_HWND.load(Ordering::SeqCst) as HWND;
    if hwnd.is_null() || unsafe { IsWindow(hwnd) == 0 || GetParent(hwnd) != tray } {
        attach();
        hwnd = BAR_HWND.load(Ordering::SeqCst) as HWND;
        if hwnd.is_null() {
            return;
        }
    }

    let mut tray_rect = RECT::default();
    if unsafe { GetWindowRect(tray, &mut tray_rect) } == 0 {
        return;
    }
    let tray_h = (tray_rect.bottom - tray_rect.top).max(32);
    let tray_w = tray_rect.right - tray_rect.left;
    if tray_w < 200 {
        return;
    }

    let notify = unsafe { FindWindowExW(tray, null_mut(), wide("TrayNotifyWnd").as_ptr(), null()) };
    let mut notify_rect = RECT::default();
    let notify_left = if !notify.is_null() && unsafe { GetWindowRect(notify, &mut notify_rect) } != 0
    {
        notify_rect.left
    } else {
        tray_rect.right - 200
    };

    let mut scan = SiblingScan {
        self_hwnd: hwnd,
        tray_rect,
        notify_left,
        rebar_right: tray_rect.left,
        leftmost_widget: notify_left,
    };
    unsafe {
        EnumChildWindows(tray, enum_tray_children, (&mut scan as *mut SiblingScan) as LPARAM);
    }

    let dpi = win::window_dpi(tray);
    let dark = win::is_system_dark();
    let devices = state::devices();
    let mut entries = build_entries(&devices, dark);

    let screen_dc = unsafe { GetDC(null_mut()) };
    if screen_dc.is_null() {
        return;
    }
    let measure_dc = unsafe { CreateCompatibleDC(screen_dc) };
    if measure_dc.is_null() {
        unsafe { ReleaseDC(null_mut(), screen_dc) };
        return;
    }

    let font_label = create_bar_font(dpi, FW_NORMAL);
    let font_value = create_bar_font(dpi, FW_MEDIUM);

    let pad_x = scale(8, dpi);
    let gap_lv = scale(7, dpi);
    let gap_col = scale(12, dpi);
    let line_h = measure_text(measure_dc, font_value, "100%").cy.max(scale(16, dpi));

    let calc_col = |slice: &[Entry]| -> (i32, i32, i32) {
        let lw = slice
            .iter()
            .map(|e| measure_text(measure_dc, font_label, &e.label).cx)
            .max()
            .unwrap_or(scale(28, dpi));
        let vw = slice
            .iter()
            .map(|e| measure_text(measure_dc, font_value, &e.value).cx)
            .max()
            .unwrap_or(scale(20, dpi));
        (lw, vw, lw + gap_lv + vw)
    };

    let avail_w = (scan.leftmost_widget - scan.rebar_right - scale(16, dpi)).max(scale(64, dpi));
    if entries.len() > 2 {
        let (_, _, c0) = calc_col(&entries[0..2]);
        let (_, _, c1) = calc_col(&entries[2..]);
        if pad_x * 2 + c0 + gap_col + c1 > avail_w {
            entries.truncate(2);
        }
    }

    let cols = if entries.len() > 2 { 2 } else { 1 };
    let (lw0, vw0, cw0) = calc_col(&entries[..entries.len().min(2)]);
    let (lw1, vw1, cw1) = if cols == 2 {
        calc_col(&entries[2..])
    } else {
        (0, 0, 0)
    };
    let width = if cols == 2 {
        pad_x * 2 + cw0 + gap_col + cw1
    } else {
        pad_x * 2 + cw0
    }
    .min(avail_w)
    .max(scale(64, dpi));
    let height = tray_h;

    let gap_right = scale(6, dpi);
    let local_x = (scan.leftmost_widget - gap_right - width - tray_rect.left)
        .max(scan.rebar_right - tray_rect.left + scale(4, dpi));
    let bounds = RECT {
        left: local_x,
        top: 0,
        right: local_x + width,
        bottom: height,
    };

    let bounds_changed = {
        let mut last = LAST_BOUNDS.lock().unwrap_or_else(|e| e.into_inner());
        let changed = *last != Some(bounds);
        *last = Some(bounds);
        changed
    };

    if !force_redraw && !bounds_changed {
        unsafe {
            DeleteObject(font_label);
            DeleteObject(font_value);
            DeleteDC(measure_dc);
            ReleaseDC(null_mut(), screen_dc);
        }
        return;
    }

    unsafe {
        SetWindowPos(
            hwnd,
            null_mut(), // HWND_TOP = 0，确保位于 DesktopWindowContentBridge 之上
            bounds.left,
            bounds.top,
            width,
            height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }

    // 绘制 32 位预乘 Alpha 位图并通过 UpdateLayeredWindow 提交。
    let dst_dc = unsafe { CreateCompatibleDC(screen_dc) };
    let scratch_dc = unsafe { CreateCompatibleDC(screen_dc) };
    if !dst_dc.is_null() && !scratch_dc.is_null() {
        if let (Some((dst_bmp, dst_ptr)), Some((scr_bmp, scr_ptr))) =
            (create_dib(screen_dc, width, height), create_dib(screen_dc, width, height))
        {
            let old_dst = unsafe { SelectObject(dst_dc, dst_bmp) };
            let old_scr = unsafe { SelectObject(scratch_dc, scr_bmp) };
            let total = (width * height) as usize;
            let dst_pixels = unsafe { std::slice::from_raw_parts_mut(dst_ptr, total) };
            let scr_pixels = unsafe { std::slice::from_raw_parts_mut(scr_ptr, total) };
            dst_pixels.fill(0);

            if HOVERED.load(Ordering::Relaxed) {
                fill_hover_pill(dst_pixels, width, height, dark, dpi);
            }

            let rows = if entries.len() == 1 { 1 } else { 2 };
            let row_gap = scale(2, dpi);
            let block_h = rows * line_h + (rows - 1) * row_gap;
            let top_y = (height - block_h) / 2;

            for (idx, entry) in entries.iter().enumerate() {
                let col = idx / 2;
                let row = idx % 2;
                let col_x = if col == 0 {
                    pad_x
                } else {
                    pad_x + cw0 + gap_col
                };
                let col_lw = if col == 0 { lw0 } else { lw1 };
                let col_vw = if col == 0 { vw0 } else { vw1 };
                let y = if rows == 1 {
                    top_y
                } else {
                    top_y + (row as i32) * (line_h + row_gap)
                };

                draw_aa_text(
                    dst_pixels,
                    width,
                    height,
                    scratch_dc,
                    scr_pixels,
                    font_label,
                    col_x,
                    y,
                    &entry.label,
                    entry.label_rgb,
                );
                let vw = measure_text(measure_dc, font_value, &entry.value).cx;
                let vx = col_x + col_lw + gap_lv + (col_vw - vw).max(0);
                draw_aa_text(
                    dst_pixels,
                    width,
                    height,
                    scratch_dc,
                    scr_pixels,
                    font_value,
                    vx,
                    y,
                    &entry.value,
                    entry.value_rgb,
                );
            }

            let size = SIZE {
                cx: width,
                cy: height,
            };
            let pt_src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                blend_op: AC_SRC_OVER,
                blend_flags: 0,
                source_constant_alpha: 255,
                alpha_format: AC_SRC_ALPHA,
            };
            unsafe {
                UpdateLayeredWindow(
                    hwnd,
                    screen_dc,
                    null(),
                    &size,
                    dst_dc,
                    &pt_src,
                    0,
                    &blend,
                    ULW_ALPHA,
                );
                SelectObject(dst_dc, old_dst);
                SelectObject(scratch_dc, old_scr);
                DeleteObject(dst_bmp);
                DeleteObject(scr_bmp);
            }
        }
    }

    unsafe {
        if !dst_dc.is_null() {
            DeleteDC(dst_dc);
        }
        if !scratch_dc.is_null() {
            DeleteDC(scratch_dc);
        }
        DeleteObject(font_label);
        DeleteObject(font_value);
        DeleteDC(measure_dc);
        ReleaseDC(null_mut(), screen_dc);
    }
}

unsafe extern "system" fn bar_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            if !TRACKING.swap(true, Ordering::Relaxed) {
                let mut tme = TRACKMOUSEEVENT {
                    cb_size: size_of::<TRACKMOUSEEVENT>() as u32,
                    dw_flags: TME_LEAVE,
                    hwnd_track: hwnd,
                    dw_hover_time: 0,
                };
                TrackMouseEvent(&mut tme);
            }
            if !HOVERED.swap(true, Ordering::Relaxed) {
                refresh(true);
            }
            0
        }
        WM_MOUSELEAVE => {
            TRACKING.store(false, Ordering::Relaxed);
            if HOVERED.swap(false, Ordering::Relaxed) {
                refresh(true);
            }
            0
        }
        WM_LBUTTONUP => {
            panel::show();
            0
        }
        WM_RBUTTONUP => {
            let owner = OWNER_HWND.load(Ordering::SeqCst) as HWND;
            let msg_id = MENU_MSG.load(Ordering::SeqCst);
            if !owner.is_null() && msg_id != 0 {
                PostMessageW(owner, msg_id, 0, 0);
            }
            0
        }
        WM_DESTROY => 0,
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortens_device_names_compactly() {
        assert_eq!(short_label("Xbox 控制器 1", Source::Xbox), "Xbox");
        assert_eq!(short_label("Xbox 控制器 2", Source::Xbox), "Xbox2");
        assert_eq!(short_label("ATK X1 Ultra", Source::Atk), "ATK X1");
        assert_eq!(short_label("G PRO X SUPERLIGHT", Source::Logitech), "G PRO X");
        assert_eq!(short_label("Neo80", Source::Qmk), "Neo80");
    }

    #[test]
    fn picks_up_to_four_online_entries() {
        let devs = vec![
            Device {
                id: "1".into(),
                name: "ATK X1".into(),
                capacity: 82,
                connected: true,
                has_reading: true,
                source: Source::Atk,
            },
            Device {
                id: "2".into(),
                name: "G PRO".into(),
                capacity: 12,
                connected: true,
                has_reading: true,
                source: Source::Logitech,
            },
        ];
        let entries = build_entries(&devs, true);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].value, "82%");
        assert_eq!(entries[1].value, "12%");
        assert_eq!(entries[1].value_rgb, (255, 108, 108)); // 低电量红
    }
}
