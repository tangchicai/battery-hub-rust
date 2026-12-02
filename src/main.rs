#![windows_subsystem = "windows"]

use std::ffi::c_void;
use std::fs::OpenOptions;
use std::io::Write;
use std::mem::{size_of, zeroed};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use battery_hub_rust::{device, panel, state};

type HWND = *mut c_void;
type HINSTANCE = *mut c_void;
type HMENU = *mut c_void;
type HICON = *mut c_void;
type HCURSOR = *mut c_void;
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
struct GUID {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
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
    fn GetModuleHandleW(module_name: *const u16) -> HINSTANCE;
    fn RegisterWindowMessageW(name: *const u16) -> u32;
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

const WM_DESTROY: u32 = 0x0002;
const WM_CLOSE: u32 = 0x0010;
const WM_COMMAND: u32 = 0x0111;
const WM_TIMER: u32 = 0x0113;
const WM_NULL: u32 = 0x0000;
const WM_CONTEXTMENU: u32 = 0x007b;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_RBUTTONUP: u32 = 0x0205;
const WM_APP: u32 = 0x8000;
const TRAY_CALLBACK: u32 = WM_APP + 1;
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
const MF_SEPARATOR: u32 = 0x800;
const MF_DISABLED: u32 = 0x2;
const MF_GRAYED: u32 = 0x1;
const TPM_RIGHTBUTTON: u32 = 0x2;
const TPM_BOTTOMALIGN: u32 = 0x20;
const TPM_RETURNCMD: u32 = 0x100;

const ID_REFRESH: usize = 1;
const ID_QUIT: usize = 2;
const ID_DEVICE_BASE: usize = 1001;
const TIMER_REFRESH: usize = 1;
const REFRESH_MS: u32 = 60_000;
const ERROR_ALREADY_EXISTS: u32 = 183;
const WM_SCAN_DONE: u32 = WM_APP + 2;

static SCANNING: AtomicBool = AtomicBool::new(false);
// Explorer 重启时广播的 "TaskbarCreated" 消息 ID，0 表示尚未注册。
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn copy_wide(value: &str, target: &mut [u16]) {
    let units: Vec<u16> = value.encode_utf16().collect();
    let length = units.len().min(target.len().saturating_sub(1));
    target[..length].copy_from_slice(&units[..length]);
    target[length] = 0;
}

fn debug_log(message: &str) {
    if std::env::var_os("BATTERY_HUB_RUST_DEBUG").is_none() {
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

fn tooltip_text() -> String {
    let mut lines = vec!["Battery Hub Rust".to_string()];
    let devices = state::devices();
    if devices.is_empty() {
        if SCANNING.load(Ordering::SeqCst) {
            lines.push("正在扫描蓝牙 / ATK / Xbox…".to_string());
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
    data.uflags = NIF_TIP;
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
    data.hicon = unsafe { LoadIconW(null_mut(), IDI_APPLICATION as *const u16) };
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
}

fn show_menu(hwnd: HWND) {
    let menu = unsafe { CreatePopupMenu() };
    if menu.is_null() {
        return;
    }

    let refresh_text = wide("刷新");
    let quit_text = wide("退出");
    let command;
    unsafe {
        AppendMenuW(menu, MF_STRING, ID_REFRESH, refresh_text.as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, null_mut());

        // 锁只覆盖菜单文本的生成；TrackPopupMenu 会运行自己的消息循环，
        // 不能在它返回前一直持有设备锁，否则扫描完成的 WM_SCAN_DONE
        // 会在同一线程里再次加锁，直接死锁。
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
            refresh(hwnd);
            0
        }
        WM_SCAN_DONE => {
            update_tray(hwnd);
            panel::invalidate();
            0
        }
        WM_COMMAND => {
            match wparam & 0xffff {
                ID_REFRESH => refresh(hwnd),
                ID_QUIT => {
                    DestroyWindow(hwnd);
                }
                _ => {}
            }
            0
        }
        TRAY_CALLBACK => {
            let event = (lparam as u32) & 0xffff;
            if event == WM_LBUTTONUP {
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
            remove_tray(hwnd);
            PostQuitMessage(0);
            0
        }
        _ => {
            let taskbar_created = TASKBAR_CREATED.load(Ordering::SeqCst);
            if taskbar_created != 0 && msg == taskbar_created {
                // Explorer 崩溃/重启后托盘图标会消失，重新添加。
                add_tray(hwnd);
                0
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
    }
}

fn main() {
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

        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            window_title.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            (-3isize) as HWND,
            null_mut(),
            instance,
            null_mut(),
        );
        if hwnd.is_null() {
            return;
        }
        panel::create(instance);
        refresh(hwnd);
        let added = add_tray(hwnd);
        debug_log(&format!("tray_add={added}"));
        TASKBAR_CREATED.store(
            RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
            Ordering::SeqCst,
        );
        SetTimer(hwnd, TIMER_REFRESH, REFRESH_MS, None);

        let mut message: MSG = zeroed();
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}
