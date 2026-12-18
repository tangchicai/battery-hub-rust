// 共享 Win32 FFI 工具、自适应暗黑模式（Dark Mode）与 HiDPI 辅助。
use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::OnceLock;

pub type HANDLE = *mut c_void;
pub type HWND = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GUID {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> HANDLE;
    fn GetProcAddress(module: HANDLE, name: *const u8) -> *mut c_void;
}

#[link(name = "advapi32")]
extern "system" {
    fn RegGetValueW(
        hkey: isize,
        sub_key: *const u16,
        value: *const u16,
        flags: u32,
        key_type: *mut u32,
        data: *mut c_void,
        data_len: *mut u32,
    ) -> i32;
}

const HKEY_CURRENT_USER: isize = -2147483647; // 0x80000001
const RRF_RT_REG_DWORD: u32 = 0x0000_0010;
const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
const DWMWA_USE_IMMERSIVE_DARK_MODE_OLD: u32 = 19;

pub fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn parse_multi_sz(buffer: &[u16]) -> Vec<String> {
    let mut result = Vec::new();
    let mut start = 0usize;
    for (index, unit) in buffer.iter().enumerate() {
        if *unit != 0 {
            continue;
        }
        if index > start {
            result.push(String::from_utf16_lossy(&buffer[start..index]));
        }
        start = index + 1;
    }
    result
}

pub fn load_dll(name: &str) -> HANDLE {
    unsafe { LoadLibraryW(wide(name).as_ptr()) }
}

pub fn load_proc(module: HANDLE, name: &[u8]) -> *mut c_void {
    unsafe { GetProcAddress(module, name.as_ptr()) }
}

fn read_personalize_dword(value_name: &str) -> Option<u32> {
    let sub_key = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let value = wide(value_name);
    let mut data = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            sub_key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut data as *mut u32).cast(),
            &mut size,
        )
    };
    if status == 0 { Some(data) } else { None }
}

/// Windows 应用主题是否为深色模式（AppsUseLightTheme == 0）。
pub fn is_dark_mode() -> bool {
    read_personalize_dword("AppsUseLightTheme") == Some(0)
}

/// Windows 任务栏/系统主题是否为深色模式（SystemUsesLightTheme == 0）。
pub fn is_system_dark() -> bool {
    read_personalize_dword("SystemUsesLightTheme")
        .map(|v| v == 0)
        .unwrap_or_else(is_dark_mode)
}

/// 判断 WM_SETTINGCHANGE 是否涉及系统亮暗主题切换。
pub fn is_theme_change(lparam: isize) -> bool {
    if lparam == 0 {
        return true;
    }
    const TARGET: &[u16] = &[
        b'I' as u16, b'm' as u16, b'm' as u16, b'e' as u16, b'r' as u16, b's' as u16, b'i' as u16,
        b'v' as u16, b'e' as u16, b'C' as u16, b'o' as u16, b'l' as u16, b'o' as u16, b'r' as u16,
        b'S' as u16, b'e' as u16, b't' as u16,
    ];
    let ptr = lparam as *const u16;
    unsafe {
        for (i, expected) in TARGET.iter().enumerate() {
            if *ptr.add(i) != *expected {
                return false;
            }
        }
        *ptr.add(TARGET.len()) == 0
    }
}

type SetPreferredAppModeFn = unsafe extern "system" fn(i32) -> i32;
type FlushMenuThemesFn = unsafe extern "system" fn();

struct UxThemeApi {
    set_preferred_app_mode: Option<SetPreferredAppModeFn>,
    flush_menu_themes: Option<FlushMenuThemesFn>,
}

fn uxtheme_api() -> &'static UxThemeApi {
    static API: OnceLock<UxThemeApi> = OnceLock::new();
    API.get_or_init(|| unsafe {
        let module = load_dll("uxtheme.dll");
        if module.is_null() {
            return UxThemeApi {
                set_preferred_app_mode: None,
                flush_menu_themes: None,
            };
        }
        // Windows 10 1903+ / Windows 11 未公开但稳定的序号导出：
        // 135 = SetPreferredAppMode(AllowDark = 1)，136 = FlushMenuThemes()。
        let set_mode = GetProcAddress(module, 135usize as *const u8);
        let flush = GetProcAddress(module, 136usize as *const u8);
        UxThemeApi {
            set_preferred_app_mode: (!set_mode.is_null())
                .then(|| std::mem::transmute(set_mode)),
            flush_menu_themes: (!flush.is_null()).then(|| std::mem::transmute(flush)),
        }
    })
}

/// 启用 Win32 原生托盘右键菜单随系统自动切换深浅色。
pub fn init_dark_mode_menus() {
    let api = uxtheme_api();
    unsafe {
        if let Some(set_mode) = api.set_preferred_app_mode {
            set_mode(1); // PreferredAppMode::AllowDark
        }
        if let Some(flush) = api.flush_menu_themes {
            flush();
        }
    }
}

pub fn flush_menu_themes() {
    if let Some(flush) = uxtheme_api().flush_menu_themes {
        unsafe { flush() };
    }
}

type DwmSetWindowAttributeFn =
    unsafe extern "system" fn(HWND, u32, *const c_void, u32) -> i32;

fn dwm_set_attr() -> Option<DwmSetWindowAttributeFn> {
    static FN: OnceLock<Option<DwmSetWindowAttributeFn>> = OnceLock::new();
    *FN.get_or_init(|| unsafe {
        let module = load_dll("dwmapi.dll");
        if module.is_null() {
            return None;
        }
        let ptr = load_proc(module, b"DwmSetWindowAttribute\0");
        (!ptr.is_null()).then(|| std::mem::transmute(ptr))
    })
}

/// 设置窗口标题栏深浅色（DWM Immersive Dark Mode，兼容 Win10 1903+ 和 Win11）。
pub fn apply_window_theme(hwnd: HWND, dark: bool) {
    if hwnd.is_null() {
        return;
    }
    let Some(set_attr) = dwm_set_attr() else {
        return;
    };
    let value: i32 = i32::from(dark);
    let size = std::mem::size_of::<i32>() as u32;
    unsafe {
        let hr = set_attr(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&value as *const i32).cast(),
            size,
        );
        if hr < 0 {
            let _ = set_attr(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE_OLD,
                (&value as *const i32).cast(),
                size,
            );
        }
    }
}

/// 开启 Per-Monitor V2 HiDPI 感知，避免高分屏界面模糊。
pub fn enable_dpi_awareness() {
    unsafe {
        let user32 = load_dll("user32.dll");
        if user32.is_null() {
            return;
        }
        let set_ctx = load_proc(user32, b"SetProcessDpiAwarenessContext\0");
        if !set_ctx.is_null() {
            let f: unsafe extern "system" fn(*mut c_void) -> i32 = std::mem::transmute(set_ctx);
            // DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2 = -4
            if f((-4isize) as *mut c_void) != 0 {
                return;
            }
        }
        let set_legacy = load_proc(user32, b"SetProcessDPIAware\0");
        if !set_legacy.is_null() {
            let f: unsafe extern "system" fn() -> i32 = std::mem::transmute(set_legacy);
            f();
        }
    }
}

type GetDpiForWindowFn = unsafe extern "system" fn(HWND) -> u32;

pub fn window_dpi(hwnd: HWND) -> i32 {
    static FN: OnceLock<Option<GetDpiForWindowFn>> = OnceLock::new();
    let get_dpi = *FN.get_or_init(|| unsafe {
        let user32 = load_dll("user32.dll");
        if user32.is_null() {
            return None;
        }
        let ptr = load_proc(user32, b"GetDpiForWindow\0");
        (!ptr.is_null()).then(|| std::mem::transmute(ptr))
    });
    if !hwnd.is_null() {
        if let Some(f) = get_dpi {
            let dpi = unsafe { f(hwnd) };
            if dpi >= 96 {
                return dpi as i32;
            }
        }
    }
    96
}

#[cfg(test)]
mod tests {
    use super::{is_theme_change, parse_multi_sz, wide};

    #[test]
    fn matches_immersive_color_set() {
        let yes = wide("ImmersiveColorSet");
        let no = wide("Environment");
        assert!(is_theme_change(0));
        assert!(is_theme_change(yes.as_ptr() as isize));
        assert!(!is_theme_change(no.as_ptr() as isize));
    }

    #[test]
    fn parses_multi_sz_strings() {
        let buf: Vec<u16> = "A".encode_utf16().chain([0]).chain("B".encode_utf16()).chain([0, 0]).collect();
        assert_eq!(parse_multi_sz(&buf), vec!["A", "B"]);
    }
}
