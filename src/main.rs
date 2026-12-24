#![windows_subsystem = "windows"]

use std::ffi::c_void;
use std::fs::OpenOptions;
use std::io::Write;
use std::mem::{size_of, zeroed};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::OnceLock;

use battery_hub_rust::win::{self, wide, GUID};
use battery_hub_rust::{device, festival, panel, state, taskbar};

type HWND = *mut c_void;
type HINSTANCE = *mut c_void;
type HMENU = *mut c_void;
type HICON = *mut c_void;
type HCURSOR = *mut c_void;
type HBITMAP = *mut c_void;
type HDC = *mut c_void;
type WPARAM = usize;
type LPARAM = isize;
type LRESULT = isize;
type ATOM = u16;

#[repr(C)]
struct POINT {
    x: i32,
    y: i32,
}

#[repr(C)]
struct RECT {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct MSG {
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    time: u32,
    pt: POINT,
}

#[repr(C)]
struct WNDCLASSW {
    style: u32,
    lpfn_wnd_proc: Option<unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT>,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: HINSTANCE,
    h_icon: HICON,
    h_cursor: HCURSOR,
    hbr_background: *mut c_void,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
}

#[repr(C)]
struct NOTIFYICONDATAW {
    cb_size: u32,
    hwnd: HWND,
    uid: u32,
    uflags: u32,
    ucallback_message: u32,
    hicon: HICON,
    sz_tip: [u16; 128],
    dw_state: u32,
    dw_state_mask: u32,
    sz_info: [u16; 256],
    u_timeout_or_version: u32,
    sz_info_title: [u16; 64],
    dw_info_flags: u32,
    guid_item: GUID,
    h_balloon_icon: HICON,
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
struct ICONINFO {
    f_icon: i32,
    x_hotspot: u32,
    y_hotspot: u32,
    hbm_mask: HBITMAP,
    hbm_color: HBITMAP,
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
        menu: HMENU,
        instance: HINSTANCE,
        param: *mut c_void,
    ) -> HWND;
    fn DefWindowProcW(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT;
    fn GetMessageW(msg: *mut MSG, hwnd: HWND, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const MSG) -> i32;
    fn DispatchMessageW(msg: *const MSG) -> LRESULT;
    fn PostQuitMessage(exit_code: i32);
    fn DestroyWindow(hwnd: HWND) -> i32;
    fn SetTimer(
        hwnd: HWND,
        id: usize,
        timeout_ms: u32,
        timer_proc: Option<unsafe extern "system" fn(HWND, u32, usize, usize)>,
    ) -> usize;
    fn KillTimer(hwnd: HWND, id: usize) -> i32;
    fn CreatePopupMenu() -> HMENU;
    fn AppendMenuW(menu: HMENU, flags: u32, item_id: usize, text: *const u16) -> i32;
    fn TrackPopupMenu(
        menu: HMENU,
        flags: u32,
        x: i32,
        y: i32,
        reserved: i32,
        hwnd: HWND,
        rect: *const RECT,
    ) -> i32;
    fn DestroyMenu(menu: HMENU) -> i32;
    fn SetForegroundWindow(hwnd: HWND) -> i32;
    fn GetCursorPos(point: *mut POINT) -> i32;
    fn PostMessageW(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> i32;
    fn LoadIconW(instance: HINSTANCE, icon_name: *const u16) -> HICON;
    fn CreateIconIndirect(info: *const ICONINFO) -> HICON;
    fn DestroyIcon(icon: HICON) -> i32;
    fn GetModuleHandleW(module_name: *const u16) -> HINSTANCE;
    fn RegisterWindowMessageW(name: *const u16) -> u32;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateDIBSection(
        hdc: HDC,
        pbmi: *const BITMAPINFOHEADER,
        usage: u32,
        bits: *mut *mut c_void,
        section: *mut c_void,
        offset: u32,
    ) -> HBITMAP;
    fn CreateBitmap(
        width: i32,
        height: i32,
        planes: u32,
        bpp: u32,
        bits: *const c_void,
    ) -> HBITMAP;
    fn DeleteObject(object: *mut c_void) -> i32;
}

#[link(name = "shell32")]
extern "system" {
    fn Shell_NotifyIconW(message: u32, data: *mut NOTIFYICONDATAW) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateMutexW(attributes: *const c_void, initial_owner: i32, name: *const u16) -> *mut c_void;
    fn GetLastError() -> u32;
}

const WM_NULL: u32 = 0x0000;
const WM_DESTROY: u32 = 0x0002;
const WM_CLOSE: u32 = 0x0010;
const WM_SETTINGCHANGE: u32 = 0x001A;
const WM_CONTEXTMENU: u32 = 0x007B;
const WM_COMMAND: u32 = 0x0111;
const WM_TIMER: u32 = 0x0113;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_RBUTTONUP: u32 = 0x0205;
const NIN_SELECT: u32 = 0x0400;
const WM_APP: u32 = 0x8000;
const TRAY_CALLBACK: u32 = WM_APP + 1;
const WM_SCAN_DONE: u32 = WM_APP + 2;
const WM_SHOW_MENU: u32 = WM_APP + 3;
const IDI_APPLICATION: usize = 32512;

const NIM_ADD: u32 = 0;
const NIM_MODIFY: u32 = 1;
const NIM_DELETE: u32 = 2;
const NIM_SETVERSION: u32 = 4;
const NIF_MESSAGE: u32 = 0x1;
const NIF_ICON: u32 = 0x2;
const NIF_TIP: u32 = 0x4;
const NIF_SHOWTIP: u32 = 0x80;
const NOTIFYICON_VERSION_4: u32 = 4;

const MF_STRING: u32 = 0x0;
const MF_CHECKED: u32 = 0x8;
const MF_SEPARATOR: u32 = 0x800;
const MF_DISABLED: u32 = 0x2;
const MF_GRAYED: u32 = 0x1;
const TPM_RIGHTBUTTON: u32 = 0x2;
const TPM_BOTTOMALIGN: u32 = 0x20;
const TPM_RETURNCMD: u32 = 0x100;

const ID_REFRESH: usize = 1;
const ID_QUIT: usize = 2;
const ID_TOGGLE_TASKBAR: usize = 3;
const ID_DEVICE_BASE: usize = 1001;
const TIMER_REFRESH: usize = 1;
const TIMER_TASKBAR_SYNC: usize = 2;
const REFRESH_MS: u32 = 60_000;
const TASKBAR_SYNC_MS: u32 = 2_000;
const ERROR_ALREADY_EXISTS: u32 = 183;

static SCANNING: AtomicBool = AtomicBool::new(false);
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
static TRAY_ICON: AtomicIsize = AtomicIsize::new(0);

fn copy_wide(value: &str, target: &mut [u16]) {
    let mut len = 0usize;
    let max = target.len().saturating_sub(1);
    for unit in value.encode_utf16() {
        if len >= max {
            break;
        }
        target[len] = unit;
        len += 1;
    }
    target[len] = 0;
}

fn debug_log(message: &str) {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    if !*ENABLED.get_or_init(|| std::env::var_os("BATTERY_HUB_RUST_DEBUG").is_some()) {
        return;
    }
    let path = std::env::temp_dir().join("battery-hub-rust.log");
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{message}");
    }
}

fn empty_icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
    unsafe {
        let mut data: NOTIFYICONDATAW = zeroed();
        data.cb_size = size_of::<NOTIFYICONDATAW>() as u32;
        data.hwnd = hwnd;
        data.uid = 1;
        data
    }
}

/// 根据任务栏深浅色、在线最低电量与当前节假日动态绘制 32x32 电池托盘图标（零资源膨胀）。
fn build_tray_icon(dark_taskbar: bool, level: Option<u8>) -> HICON {
    const SIZE: i32 = 32;
    let header = BITMAPINFOHEADER {
        bi_size: size_of::<BITMAPINFOHEADER>() as u32,
        bi_width: SIZE,
        bi_height: -SIZE, // top-down BGRA
        bi_planes: 1,
        bi_bit_count: 32,
        bi_compression: 0, // BI_RGB
        bi_size_image: 0,
        bi_x_pels_per_meter: 0,
        bi_y_pels_per_meter: 0,
        bi_clr_used: 0,
        bi_clr_important: 0,
    };
    let mut bits: *mut c_void = null_mut();
    let color_bmp = unsafe { CreateDIBSection(null_mut(), &header, 0, &mut bits, null_mut(), 0) };
    if color_bmp.is_null() || bits.is_null() {
        return unsafe { LoadIconW(null_mut(), IDI_APPLICATION as *const u16) };
    }

    let pixels = unsafe { std::slice::from_raw_parts_mut(bits as *mut u32, (SIZE * SIZE) as usize) };
    pixels.fill(0);

    // BGRA 32-bit (0xAA_RR_GG_BB in little-endian u32)
    let current_festival = festival::current();
    let stroke: u32 = if dark_taskbar { 0xFF_F2_F4_F8 } else { 0xFF_20_24_29 };
    let fill: u32 = match level {
        Some(pct) if pct <= 15 => 0xFF_E5_48_4D,
        Some(pct) if pct <= 30 => 0xFF_F2_99_4A,
        Some(_) => current_festival
            .map(|f| f.tray_fill(dark_taskbar))
            .unwrap_or(if dark_taskbar { 0xFF_4A_D2_84 } else { 0xFF_27_AE_60 }),
        None => stroke,
    };

    let set = |buf: &mut [u32], x: i32, y: i32, argb: u32| {
        if (0..SIZE).contains(&x) && (0..SIZE).contains(&y) {
            buf[(y * SIZE + x) as usize] = argb;
        }
    };
    let rect = |buf: &mut [u32], x0: i32, y0: i32, x1: i32, y1: i32, argb: u32| {
        for y in y0..=y1 {
            for x in x0..=x1 {
                set(buf, x, y, argb);
            }
        }
    };

    // 平日居中（y=8..=23）；节假日下移至 y=13..=28 给顶部像素装饰留出充足空间。
    let y0 = if current_festival.is_some() { 13 } else { 8 };
    let y1 = y0 + 15;

    // 电池外框: x = 2..=25 (2px 描边)
    rect(pixels, 2, y0, 25, y0 + 1, stroke);
    rect(pixels, 2, y1 - 1, 25, y1, stroke);
    rect(pixels, 2, y0, 3, y1, stroke);
    rect(pixels, 24, y0, 25, y1, stroke);
    // 电池正极凸起: x = 26..=29
    rect(pixels, 26, y0 + 4, 29, y1 - 4, stroke);
    // 内部电量填充条: x = 6..=21 (16px 宽)
    if let Some(pct) = level {
        let cols = ((u32::from(pct.min(100)) * 16 + 50) / 100).clamp(1, 16) as i32;
        rect(pixels, 6, y0 + 4, 6 + cols - 1, y1 - 4, fill);
    }

    // 节假日 32x32 像素装饰（自适应深浅色任务栏对比度）
    match current_festival {
        Some(festival::Festival::Christmas) => {
            let red = 0xFF_E5_39_35;
            let red_dk = 0xFF_B7_1C_1C;
            let white = if dark_taskbar { 0xFF_FF_FF_FF } else { 0xFF_F8_FA_FC };
            let brim_sh = if dark_taskbar { 0xFF_CB_D5_E1 } else { 0xFF_94_A3_B8 };
            let seam = if dark_taskbar { 0xFF_20_24_29 } else { 0xFF_47_55_69 };

            // 帽檐与电池顶框之间的 1px 分隔线，避免深色模式下白帽檐糊成一片。
            rect(pixels, 2, 14, 18, 14, seam);

            // 向左倾斜的红帽身
            rect(pixels, 7, 2, 11, 2, red);
            rect(pixels, 5, 3, 13, 3, red);
            rect(pixels, 4, 4, 14, 4, red);
            rect(pixels, 4, 5, 15, 5, red);
            rect(pixels, 6, 6, 16, 6, red);
            rect(pixels, 5, 7, 16, 7, red);
            rect(pixels, 4, 8, 17, 8, red);
            rect(pixels, 3, 9, 17, 9, red);

            // 右侧暗部阴影
            set(pixels, 11, 2, red_dk);
            set(pixels, 13, 3, red_dk);
            set(pixels, 14, 4, red_dk);
            set(pixels, 15, 5, red_dk);
            set(pixels, 16, 6, red_dk);
            set(pixels, 16, 7, red_dk);
            set(pixels, 17, 8, red_dk);
            set(pixels, 17, 9, red_dk);

            // 左侧白绒球
            rect(pixels, 2, 4, 4, 6, white);
            rect(pixels, 1, 5, 5, 5, white);
            set(pixels, 3, 3, white);
            set(pixels, 3, 7, brim_sh);
            set(pixels, 2, 7, brim_sh);
            set(pixels, 4, 6, brim_sh);
            if !dark_taskbar {
                set(pixels, 1, 4, brim_sh);
                set(pixels, 0, 5, brim_sh);
                set(pixels, 1, 6, brim_sh);
            }

            // 白色绒边帽檐
            rect(pixels, 2, 10, 18, 11, white);
            rect(pixels, 1, 11, 19, 12, white);
            rect(pixels, 2, 13, 18, 13, brim_sh);
            set(pixels, 1, 10, white);
            set(pixels, 19, 10, white);
            if !dark_taskbar {
                rect(pixels, 2, 9, 18, 9, red_dk);
                set(pixels, 0, 11, brim_sh);
                set(pixels, 0, 12, brim_sh);
                set(pixels, 20, 11, brim_sh);
                set(pixels, 20, 12, brim_sh);
            }
        }
        Some(festival::Festival::SpringFestival) => {
            let red = 0xFF_E5_39_35;
            let red_dk = 0xFF_B7_1C_1C;
            let gold = if dark_taskbar { 0xFF_FF_D5_4F } else { 0xFF_D9_77_06 };
            rect(pixels, 10, 0, 11, 1, gold);
            rect(pixels, 8, 2, 13, 3, gold);
            rect(pixels, 6, 4, 15, 5, red);
            rect(pixels, 5, 6, 16, 9, red);
            rect(pixels, 6, 10, 15, 11, red);
            rect(pixels, 9, 5, 9, 10, gold);
            rect(pixels, 12, 5, 12, 10, gold);
            rect(pixels, 6, 5, 6, 10, red_dk);
            rect(pixels, 15, 5, 15, 10, red_dk);
            rect(pixels, 8, 12, 13, 12, gold);
            rect(pixels, 10, 13, 11, 15, gold);
        }
        Some(festival::Festival::NewYear) => {
            let gold = if dark_taskbar { 0xFF_FF_D5_4F } else { 0xFF_D9_77_06 };
            let hi = if dark_taskbar { 0xFF_FF_F8_D6 } else { 0xFF_F5_9E_0B };
            let core = if dark_taskbar { 0xFF_FF_FF_FF } else { 0xFF_FD_E6_8A };
            rect(pixels, 9, 1, 9, 11, gold);
            rect(pixels, 4, 6, 14, 6, gold);
            rect(pixels, 8, 4, 10, 8, gold);
            rect(pixels, 7, 5, 11, 7, gold);
            rect(pixels, 8, 5, 10, 7, hi);
            set(pixels, 9, 6, core);
            set(pixels, 18, 2, gold);
            set(pixels, 18, 3, gold);
            set(pixels, 18, 5, gold);
            set(pixels, 18, 6, gold);
            set(pixels, 16, 4, gold);
            set(pixels, 17, 4, gold);
            set(pixels, 19, 4, gold);
            set(pixels, 20, 4, gold);
            set(pixels, 18, 4, hi);
        }
        Some(festival::Festival::MidAutumn) => {
            let moon = if dark_taskbar { 0xFF_FF_DF_6B } else { 0xFF_D9_77_06 };
            let hi = if dark_taskbar { 0xFF_FF_F4_B8 } else { 0xFF_F5_9E_0B };
            for y in 0..=12 {
                for x in 2..=16 {
                    let dx1 = x as f32 - 9.0;
                    let dy1 = y as f32 - 6.0;
                    let dx2 = x as f32 - 12.2;
                    let dy2 = y as f32 - 4.8;
                    if dx1 * dx1 + dy1 * dy1 <= 30.0 && dx2 * dx2 + dy2 * dy2 >= 20.0 {
                        set(pixels, x, y, if dx1 < -1.0 { hi } else { moon });
                    }
                }
            }
        }
        Some(festival::Festival::Halloween) => {
            let org = 0xFF_FF_8C_2B;
            let org_dk = 0xFF_D3_54_00;
            let stem = 0xFF_4A_D2_84;
            let eye = 0xFF_20_24_29;
            rect(pixels, 10, 1, 11, 3, stem);
            set(pixels, 12, 1, stem);
            rect(pixels, 6, 4, 15, 4, org);
            rect(pixels, 4, 5, 17, 11, org);
            rect(pixels, 6, 12, 15, 12, org);
            rect(pixels, 4, 6, 4, 10, org_dk);
            rect(pixels, 17, 6, 17, 10, org_dk);
            rect(pixels, 7, 6, 8, 7, eye);
            rect(pixels, 13, 6, 14, 7, eye);
            rect(pixels, 7, 10, 8, 10, eye);
            rect(pixels, 9, 11, 12, 11, eye);
            rect(pixels, 13, 10, 14, 10, eye);
        }
        None => {}
    }

    // 32x32 1bpp AND mask = (32 / 8) * 32 = 128 bytes
    let mask_bits = [0u8; 128];
    let mask_bmp = unsafe { CreateBitmap(SIZE, SIZE, 1, 1, mask_bits.as_ptr().cast()) };
    let info = ICONINFO {
        f_icon: 1,
        x_hotspot: 0,
        y_hotspot: 0,
        hbm_mask: mask_bmp,
        hbm_color: color_bmp,
    };
    let icon = unsafe { CreateIconIndirect(&info) };
    unsafe {
        DeleteObject(color_bmp);
        if !mask_bmp.is_null() {
            DeleteObject(mask_bmp);
        }
    }
    if icon.is_null() {
        unsafe { LoadIconW(null_mut(), IDI_APPLICATION as *const u16) }
    } else {
        icon
    }
}

fn lowest_online_battery() -> Option<u8> {
    state::devices()
        .into_iter()
        .filter(|d| d.connected && d.has_reading)
        .map(|d| d.capacity)
        .min()
}

fn replace_tray_icon() -> HICON {
    let icon = build_tray_icon(win::is_system_dark(), lowest_online_battery());
    let old = TRAY_ICON.swap(icon as isize, Ordering::SeqCst) as HICON;
    if !old.is_null() {
        unsafe { DestroyIcon(old) };
    }
    icon
}

fn destroy_tray_icon() {
    let old = TRAY_ICON.swap(0, Ordering::SeqCst) as HICON;
    if !old.is_null() {
        unsafe { DestroyIcon(old) };
    }
}

fn tooltip_text() -> String {
    let title = match festival::current() {
        Some(f) => format!("Battery Hub Rust · {}", f.greeting()),
        None => "Battery Hub Rust".to_string(),
    };
    let mut lines = vec![title];
    let devices = state::devices();
    if devices.is_empty() {
        if SCANNING.load(Ordering::SeqCst) {
            lines.push("正在扫描蓝牙 / ATK / 罗技 / Xbox / QMK…".to_string());
        } else {
            lines.push("未发现电量设备".to_string());
        }
    } else {
        for device in devices.iter().take(4) {
            let percent = if device.has_reading {
                format!("{}%", device.capacity)
            } else {
                "--".to_string()
            };
            let status = if !device.has_reading {
                "（待读取）"
            } else if device.connected {
                ""
            } else {
                "（离线）"
            };
            lines.push(format!("{} {}{}", device.name, percent, status));
        }
    }
    lines.join("\n")
}

fn update_tray(hwnd: HWND) {
    let mut data = empty_icon_data(hwnd);
    data.uflags = NIF_TIP | NIF_ICON;
    data.hicon = replace_tray_icon();
    copy_wide(&tooltip_text(), &mut data.sz_tip);
    unsafe {
        Shell_NotifyIconW(NIM_MODIFY, &mut data);
    }
}

fn refresh(hwnd: HWND) {
    if SCANNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let hwnd_value = hwnd as usize;
    std::thread::spawn(move || {
        let devices = device::scan_all();
        debug_log(&format!("refresh devices={}", devices.len()));
        state::record(&devices);
        state::set_devices(devices);
        SCANNING.store(false, Ordering::SeqCst);
        unsafe {
            PostMessageW(hwnd_value as HWND, WM_SCAN_DONE, 0, 0);
        }
    });
}

fn add_tray(hwnd: HWND) -> i32 {
    let mut data = empty_icon_data(hwnd);
    data.uflags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
    data.ucallback_message = TRAY_CALLBACK;
    data.hicon = replace_tray_icon();
    copy_wide(&tooltip_text(), &mut data.sz_tip);
    unsafe {
        let added = Shell_NotifyIconW(NIM_ADD, &mut data);
        data.u_timeout_or_version = NOTIFYICON_VERSION_4;
        Shell_NotifyIconW(NIM_SETVERSION, &mut data);
        added
    }
}

fn remove_tray(hwnd: HWND) {
    let mut data = empty_icon_data(hwnd);
    unsafe {
        Shell_NotifyIconW(NIM_DELETE, &mut data);
    }
    destroy_tray_icon();
}

fn show_menu(hwnd: HWND) {
    let menu = unsafe { CreatePopupMenu() };
    if menu.is_null() {
        return;
    }

    let refresh_text = wide("刷新");
    let taskbar_text = wide("显示任务栏电量");
    let quit_text = wide("退出");
    let taskbar_flags = MF_STRING | if taskbar::is_enabled() { MF_CHECKED } else { 0 };
    let command;
    unsafe {
        AppendMenuW(menu, MF_STRING, ID_REFRESH, refresh_text.as_ptr());
        AppendMenuW(menu, taskbar_flags, ID_TOGGLE_TASKBAR, taskbar_text.as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, null_mut());

        {
            let devices = state::devices();
            if devices.is_empty() {
                let none = wide("未发现电量设备");
                AppendMenuW(
                    menu,
                    MF_STRING | MF_DISABLED | MF_GRAYED,
                    0,
                    none.as_ptr(),
                );
            } else {
                for (index, device) in devices.iter().take(12).enumerate() {
                    let percent = if device.has_reading {
                        format!("{}%", device.capacity)
                    } else {
                        "--".to_string()
                    };
                    let status = if !device.has_reading {
                        "（待读取）"
                    } else if device.connected {
                        ""
                    } else {
                        "（离线）"
                    };
                    let label = wide(&format!("{}  {}{}", device.name, percent, status));
                    AppendMenuW(
                        menu,
                        MF_STRING | MF_DISABLED | MF_GRAYED,
                        ID_DEVICE_BASE + index,
                        label.as_ptr(),
                    );
                }
            }
        }

        AppendMenuW(menu, MF_SEPARATOR, 0, null_mut());
        AppendMenuW(menu, MF_STRING, ID_QUIT, quit_text.as_ptr());

        let mut point = POINT { x: 0, y: 0 };
        GetCursorPos(&mut point);
        SetForegroundWindow(hwnd);
        command = TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | TPM_RETURNCMD,
            point.x,
            point.y,
            0,
            hwnd,
            null_mut(),
        );
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
    }

    match command as usize {
        ID_REFRESH => refresh(hwnd),
        ID_TOGGLE_TASKBAR => taskbar::set_enabled(!taskbar::is_enabled()),
        ID_QUIT => {
            unsafe { DestroyWindow(hwnd) };
        }
        _ => {}
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_TIMER => {
            if wparam == TIMER_REFRESH {
                refresh(hwnd);
            } else if wparam == TIMER_TASKBAR_SYNC {
                taskbar::refresh(false);
            }
            0
        }
        WM_SCAN_DONE => {
            update_tray(hwnd);
            panel::invalidate();
            taskbar::refresh(true);
            0
        }
        WM_SHOW_MENU => {
            show_menu(hwnd);
            0
        }
        WM_SETTINGCHANGE => {
            if win::is_theme_change(lparam) {
                win::flush_menu_themes();
                update_tray(hwnd);
                panel::refresh_theme();
                taskbar::refresh(true);
            }
            0
        }
        WM_COMMAND => {
            match wparam & 0xffff {
                ID_REFRESH => refresh(hwnd),
                ID_TOGGLE_TASKBAR => taskbar::set_enabled(!taskbar::is_enabled()),
                ID_QUIT => {
                    DestroyWindow(hwnd);
                }
                _ => {}
            }
            0
        }
        TRAY_CALLBACK => {
            let event = (lparam as u32) & 0xffff;
            if event == WM_LBUTTONUP || event == NIN_SELECT {
                panel::show();
            } else if event == WM_RBUTTONUP || event == WM_CONTEXTMENU {
                show_menu(hwnd);
            }
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, TIMER_REFRESH);
            KillTimer(hwnd, TIMER_TASKBAR_SYNC);
            taskbar::destroy();
            remove_tray(hwnd);
            panel::destroy();
            PostQuitMessage(0);
            0
        }
        _ => {
            let taskbar_created = TASKBAR_CREATED.load(Ordering::SeqCst);
            if taskbar_created != 0 && msg == taskbar_created {
                // Explorer 崩溃/重启后托盘图标和任务栏电量条会消失，重新挂载。
                add_tray(hwnd);
                taskbar::reattach();
                0
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
    }
}

fn main() {
    win::enable_dpi_awareness();
    win::init_dark_mode_menus();

    unsafe {
        let mutex_name = wide("Local\\BatteryHubRustTray");
        let _mutex = CreateMutexW(null_mut(), 0, mutex_name.as_ptr());
        let mutex_error = GetLastError();
        debug_log(&format!("mutex={_mutex:?} err={mutex_error}"));
        if !_mutex.is_null() && mutex_error == ERROR_ALREADY_EXISTS {
            return;
        }

        let instance = GetModuleHandleW(null_mut());
        let class_name = wide("BatteryHubRustTray");
        let window_title = wide("Battery Hub Rust");
        let class = WNDCLASSW {
            style: 0,
            lpfn_wnd_proc: Some(window_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: instance,
            h_icon: null_mut(),
            h_cursor: null_mut(),
            hbr_background: null_mut(),
            lpsz_menu_name: null_mut(),
            lpsz_class_name: class_name.as_ptr(),
        };

        if RegisterClassW(&class) == 0 {
            return;
        }

        // 注意：不能用 HWND_MESSAGE 作为父窗口，否则收不到 TaskbarCreated 和 WM_SETTINGCHANGE 广播。
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            window_title.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance,
            null_mut(),
        );
        if hwnd.is_null() {
            return;
        }
        panel::create(instance);
        taskbar::init(instance, hwnd, WM_SHOW_MENU);
        refresh(hwnd);
        let added = add_tray(hwnd);
        debug_log(&format!("tray_add={added}"));
        TASKBAR_CREATED.store(
            RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
            Ordering::SeqCst,
        );
        SetTimer(hwnd, TIMER_REFRESH, REFRESH_MS, None);
        SetTimer(hwnd, TIMER_TASKBAR_SYNC, TASKBAR_SYNC_MS, None);

        let mut message: MSG = zeroed();
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}
