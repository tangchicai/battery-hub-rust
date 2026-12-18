// Xbox 控制器电量：走 Windows 自带的 XInput，支持 Xbox 无线适配器（2.4G 接收器）。
use std::sync::OnceLock;

use crate::device::{Device, Source};
use crate::hid;
use crate::wgi;
use crate::win::{load_dll, load_proc};

type XInputGetState = unsafe extern "system" fn(u32, *mut XInputState) -> u32;
type XInputGetBatteryInformation =
    unsafe extern "system" fn(u32, u8, *mut BatteryInformation) -> u32;

#[repr(C)]
#[derive(Default)]
struct XInputState {
    packet_number: u32,
    gamepad: [u8; 12],
}

#[repr(C)]
#[derive(Default)]
struct BatteryInformation {
    battery_type: u8,
    battery_level: u8,
}

#[derive(Clone, Copy)]
struct Api {
    get_state: Option<XInputGetState>,
    get_battery: XInputGetBatteryInformation,
    dll: &'static str,
}

fn api() -> Option<Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    *API.get_or_init(|| unsafe {
        for dll in ["xinput1_4.dll", "xinput1_3.dll", "xinput9_1_0.dll"] {
            let module = load_dll(dll);
            if module.is_null() {
                continue;
            }
            let battery = load_proc(module, b"XInputGetBatteryInformation\0");
            if battery.is_null() {
                continue;
            }
            let state = load_proc(module, b"XInputGetState\0");
            return Some(Api {
                get_state: (!state.is_null()).then(|| std::mem::transmute(state)),
                get_battery: std::mem::transmute(battery),
                dll,
            });
        }
        None
    })
}

fn level_percent(level: u8) -> u8 {
    match level {
        0 => 5,
        1 => 35,
        2 => 65,
        _ => 100,
    }
}

fn error_label(code: u32) -> &'static str {
    match code {
        0 => "ok",
        1167 => "not_connected",
        _ => "error",
    }
}

fn battery_type_label(value: u8) -> &'static str {
    match value {
        0 => "disconnected",
        1 => "wired",
        2 => "alkaline",
        3 => "nimh",
        _ => "unknown",
    }
}

fn battery_level_label(value: u8) -> &'static str {
    match value {
        0 => "empty",
        1 => "low",
        2 => "medium",
        3 => "full",
        _ => "unknown",
    }
}

pub fn scan() -> Vec<Device> {
    let Some(api) = api() else {
        return Vec::new();
    };

    // 先收集每个槽位：Some(level) 为 XInput 直接读数；None 表示已连接但
    // XInput 读不到电量，需要回退。有线（battery_type == 1）不显示。
    let mut slots: Vec<(u32, Option<u8>)> = Vec::new();
    for slot in 0..4u32 {
        let mut state = XInputState::default();
        let state_connected = api
            .get_state
            .map(|get_state| unsafe { get_state(slot, &mut state) } == 0)
            .unwrap_or(false);
        let mut info = BatteryInformation::default();
        let result = unsafe { (api.get_battery)(slot, 0, &mut info) };
        if result == 0 && (info.battery_type == 2 || info.battery_type == 3) {
            slots.push((slot, Some(level_percent(info.battery_level))));
            continue;
        }
        if !state_connected || info.battery_type == 1 {
            continue;
        }
        slots.push((slot, None));
    }

    // 只有恰好一个手柄待读取时才使用 WGI / HID 回退值，避免多手柄电量串号。
    let needs_fallback = slots.iter().filter(|(_, level)| level.is_none()).count();
    let fallback_level = if needs_fallback == 1 {
        wgi::battery().or_else(hid::xbox_hid_battery)
    } else {
        None
    };

    slots
        .into_iter()
        .map(|(slot, reading)| {
            let level = reading.or(fallback_level);
            Device {
                id: format!("xinput:{slot}"),
                name: format!("Xbox 控制器 {}", slot + 1),
                capacity: level.unwrap_or(0),
                connected: true,
                has_reading: level.is_some(),
                source: Source::Xbox,
            }
        })
        .collect()
}

/// 诊断用：不只看电量，还把 XInput 槽位的连接状态和错误码打出来。
pub fn diagnose() -> Vec<String> {
    let Some(api) = api() else {
        return vec![
            "xinput: 未找到可用的 XInput DLL（xinput1_4.dll / xinput1_3.dll）".to_string(),
        ];
    };

    let mut lines = vec![format!(
        "xinput: dll={} state_api={} battery_api=ok",
        api.dll,
        if api.get_state.is_some() {
            "ok"
        } else {
            "missing"
        }
    )];
    let mut any_connected = false;

    for slot in 0..4u32 {
        let state_code = api.get_state.map(|get_state| {
            let mut state = XInputState::default();
            unsafe { get_state(slot, &mut state) }
        });
        let mut info = BatteryInformation::default();
        let battery_code = unsafe { (api.get_battery)(slot, 0, &mut info) };
        if state_code == Some(0) || battery_code == 0 {
            any_connected = true;
            lines.push(format!(
                "slot{} state={}({}) battery={}(0x{:X}) type={} level={}",
                slot,
                state_code.map(error_label).unwrap_or("missing"),
                state_code
                    .map(|code| format!("0x{code:X}"))
                    .unwrap_or_else(|| "-".to_string()),
                error_label(battery_code),
                battery_code,
                battery_type_label(info.battery_type),
                battery_level_label(info.battery_level)
            ));
        }
    }

    if !any_connected {
        lines.push(
            "4 个 XInput 槽位都没有已连接控制器（not_connected=1167）".to_string(),
        );
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::{battery_level_label, battery_type_label, error_label, level_percent};

    #[test]
    fn maps_xinput_levels() {
        assert_eq!(level_percent(0), 5);
        assert_eq!(level_percent(1), 35);
        assert_eq!(level_percent(2), 65);
        assert_eq!(level_percent(3), 100);
        assert_eq!(level_percent(9), 100);
    }

    #[test]
    fn labels_xinput_values() {
        assert_eq!(error_label(0), "ok");
        assert_eq!(error_label(1167), "not_connected");
        assert_eq!(battery_type_label(1), "wired");
        assert_eq!(battery_type_label(3), "nimh");
        assert_eq!(battery_level_label(2), "medium");
    }
}
