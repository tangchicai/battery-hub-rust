// 读取 Windows 已配对蓝牙设备的电池属性，不经过 VIA / HID 协议。
// 数据来源：SetupAPI 设备属性 DEVPKEY_Bluetooth_Battery。
use std::collections::HashSet;
use std::ffi::c_void;
use std::sync::OnceLock;

use crate::device::{Device, Source};

type CONFIGRET = u32;
type DEVNODE = u32;

type CMGetDeviceIDListSizeW = unsafe extern "system" fn(*mut u32, *const u16, u32) -> CONFIGRET;
type CMGetDeviceIDListW = unsafe extern "system" fn(*const u16, *mut u16, u32, u32) -> CONFIGRET;
type CMLocateDevNodeW = unsafe extern "system" fn(*mut DEVNODE, *const u16, u32) -> CONFIGRET;
type CMGetDevNodePropertyW =
    unsafe extern "system" fn(DEVNODE, *const DEVPROPKEY, *mut u32, *mut u8, *mut u32, u32) -> CONFIGRET;

const CR_SUCCESS: CONFIGRET = 0;
const CM_GETIDLIST_FILTER_PRESENT: u32 = 0x0000_0100;
const CM_GETIDLIST_FILTER_CLASS: u32 = 0x0000_0200;
const BATTERY_PROPERTY_SIZE: usize = 512;

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
}

struct CfgApi {
    list_size: CMGetDeviceIDListSizeW,
    list: CMGetDeviceIDListW,
    locate: CMLocateDevNodeW,
    property: CMGetDevNodePropertyW,
}

fn cfg_api() -> Option<&'static CfgApi> {
    static API: OnceLock<Option<CfgApi>> = OnceLock::new();
    API.get_or_init(|| unsafe {
        let module = LoadLibraryW(wide("cfgmgr32.dll").as_ptr());
        if module.is_null() {
            return None;
        }
        let list_size = GetProcAddress(module, b"CM_Get_Device_ID_List_SizeW\0".as_ptr());
        let list = GetProcAddress(module, b"CM_Get_Device_ID_ListW\0".as_ptr());
        let locate = GetProcAddress(module, b"CM_Locate_DevNodeW\0".as_ptr());
        let property = GetProcAddress(module, b"CM_Get_DevNode_PropertyW\0".as_ptr());
        if list_size.is_null() || list.is_null() || locate.is_null() || property.is_null() {
            return None;
        }
        Some(CfgApi {
            list_size: std::mem::transmute(list_size),
            list: std::mem::transmute(list),
            locate: std::mem::transmute(locate),
            property: std::mem::transmute(property),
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

#[repr(C)]
struct DEVPROPKEY {
    fmtid: GUID,
    pid: u32,
}

const BATTERY_KEY: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID {
        data1: 0x104e_a319,
        data2: 0x6ee2,
        data3: 0x4701,
        data4: [0xbd, 0x47, 0x8d, 0xdb, 0xf4, 0x25, 0xbb, 0xe5],
    },
    pid: 2,
};

const NAME_KEY: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID {
        data1: 0xb725_f130,
        data2: 0x47ef,
        data3: 0x101a,
        data4: [0xa5, 0xf1, 0x02, 0x60, 0x8c, 0x9e, 0xeb, 0xac],
    },
    pid: 10,
};

// System.Devices.Connected（PKEY_Devices_Connected，Boolean）。
// 旧实现用的 {83DA6326-...},15 是设备节点 IsPresent 一族的属性，而扫描已按
// PRESENT 过滤，该值几乎恒为 true，反映不了蓝牙实际连接状态。
// 定义见：https://learn.microsoft.com/en-us/windows/win32/properties/props-system-devices-connected
const CONNECTED_KEY: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID {
        data1: 0x78c3_4fc8,
        data2: 0x104a,
        data3: 0x4aca,
        data4: [0x9e, 0xa4, 0x52, 0x4d, 0x52, 0x99, 0x6e, 0x57],
    },
    pid: 55,
};

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn parse_multi_sz(buffer: &[u16]) -> Vec<String> {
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

fn read_property(api: &CfgApi, node: DEVNODE, key: &DEVPROPKEY) -> Option<Vec<u8>> {
    let mut property_type = 0u32;
    let mut size = BATTERY_PROPERTY_SIZE as u32;
    let mut buffer = vec![0u8; BATTERY_PROPERTY_SIZE];
    let result = unsafe {
        (api.property)(
            node,
            key,
            &mut property_type,
            buffer.as_mut_ptr(),
            &mut size,
            0,
        )
    };
    if result != CR_SUCCESS || size == 0 {
        return None;
    }
    buffer.truncate(size as usize);
    Some(buffer)
}

fn utf16_string(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .take_while(|unit| *unit != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

/// 扫描 Windows 蓝牙设备；没有电池属性的设备会被跳过。
pub fn scan() -> Vec<Device> {
    let Some(api) = cfg_api() else {
        return Vec::new();
    };

    let class_filter = wide("{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}");
    let flags = CM_GETIDLIST_FILTER_CLASS | CM_GETIDLIST_FILTER_PRESENT;
    let mut length = 0u32;
    let result = unsafe { (api.list_size)(&mut length, class_filter.as_ptr(), flags) };
    if result != CR_SUCCESS || length == 0 {
        return Vec::new();
    }

    let mut buffer = vec![0u16; length as usize];
    let result = unsafe {
        (api.list)(class_filter.as_ptr(), buffer.as_mut_ptr(), length, flags)
    };
    if result != CR_SUCCESS {
        return Vec::new();
    }

    let mut seen = HashSet::new();
    let mut devices = Vec::new();
    for id in parse_multi_sz(&buffer) {
        if !seen.insert(id.clone()) {
            continue;
        }
        let id_wide = wide(&id);
        let mut node: DEVNODE = 0;
        if unsafe { (api.locate)(&mut node, id_wide.as_ptr(), 0) } != CR_SUCCESS {
            continue;
        }

        let Some(battery) = read_property(api, node, &BATTERY_KEY) else {
            continue;
        };
        let Some(capacity) = battery.first().copied() else {
            continue;
        };
        if capacity > 100 {
            continue;
        }

        let name = read_property(api, node, &NAME_KEY)
            .map(|value| utf16_string(&value))
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| "蓝牙设备".to_string());
        // 属性缺失时视为在线，交由两轮 miss 机制兜底标记离线。
        let connected = read_property(api, node, &CONNECTED_KEY)
            .and_then(|value| value.first().copied())
            .map(|value| value != 0)
            .unwrap_or(true);

        devices.push(Device {
            id,
            name,
            capacity,
            connected,
            has_reading: true,
            source: Source::Bluetooth,
        });
    }
    devices
}

#[cfg(test)]
mod tests {
    use super::{parse_multi_sz, utf16_string};

    #[test]
    fn parses_multi_sz() {
        let buffer: Vec<u16> = "BTHENUM\\DEV_001122334455\\7"
            .encode_utf16()
            .chain([0])
            .chain("BTHLE\\DEV_001122334455\\8".encode_utf16())
            .chain([0, 0])
            .collect();
        let ids = parse_multi_sz(&buffer);
        assert_eq!(ids.len(), 2);
        assert_eq!(ids[0], "BTHENUM\\DEV_001122334455\\7");
        assert_eq!(ids[1], "BTHLE\\DEV_001122334455\\8");
    }

    #[test]
    fn decodes_utf16_name() {
        let mut bytes = Vec::new();
        for unit in "键盘".encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes.extend_from_slice(&[0, 0]);
        assert_eq!(utf16_string(&bytes), "键盘");
    }
}
