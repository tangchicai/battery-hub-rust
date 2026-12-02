// Windows.Gaming.Input 的电池查询：只调用 WinRT ABI，不引入 windows crate。
// XInput 对部分 Xbox 接收器/蓝牙连接返回 BATTERY_TYPE_DISCONNECTED，但
// Gamepad.TryGetBatteryReport() 仍可能给出剩余/满电容量。
use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::OnceLock;

type HRESULT = i32;
type HSTRING = *mut c_void;
type HANDLE = *mut c_void;

const RO_INIT_MULTITHREADED: u32 = 1;

type RoInitializeFn = unsafe extern "system" fn(u32) -> HRESULT;
type RoUninitializeFn = unsafe extern "system" fn();
type RoGetActivationFactoryFn =
    unsafe extern "system" fn(HSTRING, *const GUID, *mut *mut c_void) -> HRESULT;
type WindowsCreateStringFn = unsafe extern "system" fn(*const u16, u32, *mut HSTRING) -> HRESULT;
type WindowsDeleteStringFn = unsafe extern "system" fn(HSTRING) -> HRESULT;

struct Api {
    ro_initialize: RoInitializeFn,
    ro_uninitialize: RoUninitializeFn,
    ro_get_activation_factory: RoGetActivationFactoryFn,
    windows_create_string: WindowsCreateStringFn,
    windows_delete_string: WindowsDeleteStringFn,
}

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> HANDLE;
    fn GetProcAddress(module: HANDLE, name: *const u8) -> *mut c_void;
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn proc(module: HANDLE, name: &[u8]) -> *mut c_void {
    unsafe { GetProcAddress(module, name.as_ptr()) }
}

fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| unsafe {
        let module = LoadLibraryW(wide("combase.dll").as_ptr());
        if module.is_null() {
            return None;
        }
        let ro_initialize = proc(module, b"RoInitialize\0");
        let ro_uninitialize = proc(module, b"RoUninitialize\0");
        let ro_get_activation_factory = proc(module, b"RoGetActivationFactory\0");
        let windows_create_string = proc(module, b"WindowsCreateString\0");
        let windows_delete_string = proc(module, b"WindowsDeleteString\0");
        if [
            ro_initialize,
            ro_uninitialize,
            ro_get_activation_factory,
            windows_create_string,
            windows_delete_string,
        ]
        .iter()
        .any(|value| value.is_null())
        {
            return None;
        }
        Some(Api {
            ro_initialize: std::mem::transmute(ro_initialize),
            ro_uninitialize: std::mem::transmute(ro_uninitialize),
            ro_get_activation_factory: std::mem::transmute(ro_get_activation_factory),
            windows_create_string: std::mem::transmute(windows_create_string),
            windows_delete_string: std::mem::transmute(windows_delete_string),
        })
    })
    .as_ref()
}

#[repr(C)]
#[derive(Clone, Copy)]
struct GUID {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

const IID_IGAMEPAD_STATICS: GUID = GUID {
    data1: 0x8bbc_e529,
    data2: 0xd49c,
    data3: 0x39e9,
    data4: [0x95, 0x60, 0xe4, 0x7d, 0xde, 0x96, 0xb7, 0xc8],
};

const IID_IGAME_CONTROLLER_BATTERY_INFO: GUID = GUID {
    data1: 0xb14a_539d,
    data2: 0xbefb,
    data3: 0x4c81,
    data4: [0x80, 0x51, 0x15, 0xec, 0xf3, 0xb1, 0x30, 0x36],
};

unsafe fn vtable(object: *mut c_void) -> *const *const c_void {
    *(object as *const *const *const c_void)
}

unsafe fn release(object: *mut c_void) {
    if object.is_null() {
        return;
    }
    let function: unsafe extern "system" fn(*mut c_void) -> u32 =
        std::mem::transmute(*vtable(object).add(2));
    function(object);
}

unsafe fn query_interface(
    object: *mut c_void,
    iid: *const GUID,
    result: *mut *mut c_void,
) -> HRESULT {
    let function: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT =
        std::mem::transmute(*vtable(object));
    function(object, iid, result)
}

unsafe fn get_gamepads(factory: *mut c_void, result: *mut *mut c_void) -> HRESULT {
    let function: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT =
        std::mem::transmute(*vtable(factory).add(10));
    function(factory, result)
}

unsafe fn vector_size(vector: *mut c_void, result: *mut u32) -> HRESULT {
    let function: unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT =
        std::mem::transmute(*vtable(vector).add(7));
    function(vector, result)
}

unsafe fn vector_get(vector: *mut c_void, index: u32, result: *mut *mut c_void) -> HRESULT {
    let function: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT =
        std::mem::transmute(*vtable(vector).add(6));
    function(vector, index, result)
}

unsafe fn try_get_battery_report(gamepad: *mut c_void, result: *mut *mut c_void) -> HRESULT {
    let function: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT =
        std::mem::transmute(*vtable(gamepad).add(6));
    function(gamepad, result)
}

unsafe fn get_full_capacity(report: *mut c_void, result: *mut *mut c_void) -> HRESULT {
    let function: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT =
        std::mem::transmute(*vtable(report).add(8));
    function(report, result)
}

unsafe fn get_remaining_capacity(report: *mut c_void, result: *mut *mut c_void) -> HRESULT {
    let function: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT =
        std::mem::transmute(*vtable(report).add(9));
    function(report, result)
}

unsafe fn reference_value(reference: *mut c_void, result: *mut i32) -> HRESULT {
    let function: unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT =
        std::mem::transmute(*vtable(reference).add(6));
    function(reference, result)
}

unsafe fn read_reference(reference: *mut c_void) -> Option<i32> {
    if reference.is_null() {
        return None;
    }
    let mut value = 0i32;
    let hr = reference_value(reference, &mut value);
    release(reference);
    if hr >= 0 {
        Some(value)
    } else {
        None
    }
}

fn percent(remaining: i32, full: i32) -> Option<u8> {
    if remaining < 0 || full <= 0 {
        return None;
    }
    let value = (remaining as i64 * 100 / full as i64).clamp(0, 100);
    Some(value as u8)
}

/// 返回第一个能提供 BatteryReport 的 Gamepad 电量；没有则 None。
pub fn battery() -> Option<u8> {
    let api = api()?;
    unsafe {
        let hr = (api.ro_initialize)(RO_INIT_MULTITHREADED);
        if hr < 0 {
            return None;
        }
        let result = battery_inner(api);
        (api.ro_uninitialize)();
        result
    }
}

unsafe fn battery_inner(api: &Api) -> Option<u8> {
    let class = wide("Windows.Gaming.Input.Gamepad");
    let mut class_id: HSTRING = null_mut();
    if (api.windows_create_string)(class.as_ptr(), class.len() as u32 - 1, &mut class_id) < 0 {
        return None;
    }

    let mut factory: *mut c_void = null_mut();
    let hr = (api.ro_get_activation_factory)(class_id, &IID_IGAMEPAD_STATICS, &mut factory);
    (api.windows_delete_string)(class_id);
    if hr < 0 || factory.is_null() {
        return None;
    }

    let mut vector: *mut c_void = null_mut();
    let hr = get_gamepads(factory, &mut vector);
    if hr < 0 || vector.is_null() {
        release(factory);
        return None;
    }
    release(factory);

    let mut size = 0u32;
    let hr = vector_size(vector, &mut size);
    if hr < 0 {
        release(vector);
        return None;
    }

    let mut answer = None;
    for index in 0..size {
        let mut gamepad: *mut c_void = null_mut();
        if vector_get(vector, index, &mut gamepad) < 0 || gamepad.is_null() {
            continue;
        }

        let mut battery_info: *mut c_void = null_mut();
        let hr = query_interface(
            gamepad,
            &IID_IGAME_CONTROLLER_BATTERY_INFO,
            &mut battery_info,
        );
        release(gamepad);
        if hr < 0 || battery_info.is_null() {
            continue;
        }

        let mut report: *mut c_void = null_mut();
        let hr = try_get_battery_report(battery_info, &mut report);
        release(battery_info);
        if hr < 0 || report.is_null() {
            continue;
        }

        let mut full_ref: *mut c_void = null_mut();
        let mut remaining_ref: *mut c_void = null_mut();
        let full_hr = get_full_capacity(report, &mut full_ref);
        let remaining_hr = get_remaining_capacity(report, &mut remaining_ref);
        release(report);

        if full_hr >= 0 && remaining_hr >= 0 {
            if let (Some(full), Some(remaining)) = (read_reference(full_ref), read_reference(remaining_ref)) {
                if let Some(value) = percent(remaining, full) {
                    answer = Some(value);
                    break;
                }
            }
        } else {
            release(full_ref);
            release(remaining_ref);
        }
    }

    release(vector);
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_battery_percentage() {
        assert_eq!(percent(50, 100), Some(50));
        assert_eq!(percent(1, 3), Some(33));
        assert_eq!(percent(100, 100), Some(100));
        assert_eq!(percent(0, 100), Some(0));
        assert_eq!(percent(10, 0), None);
    }
}
