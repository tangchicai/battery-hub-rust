// 读取 Windows 已配对蓝牙设备的电池属性，不经过 VIA / HID 协议。
// 数据来源：SetupAPI 设备属性 DEVPKEY_Bluetooth_Battery。
use std::collections::HashSet;
use std::sync::OnceLock;

use crate::device::{Device, Source};
use crate::win::{load_dll, load_proc, parse_multi_sz, wide, GUID};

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

struct CfgApi {
    list_size: CMGetDeviceIDListSizeW,
    list: CMGetDeviceIDListW,
    locate: CMLocateDevNodeW,
    property: CMGetDevNodePropertyW,
}

fn cfg_api() -> Option<&'static CfgApi> {
    static API: OnceLock<Option<CfgApi>> = OnceLock::new();
    API.get_or_init(|| unsafe {
        let module = load_dll("cfgmgr32.dll");
        if module.is_null() {
            return None;
        }
        let list_size = load_proc(module, b"CM_Get_Device_ID_List_SizeW\0");
        let list = load_proc(module, b"CM_Get_Device_ID_ListW\0");
        let locate = load_proc(module, b"CM_Locate_DevNodeW\0");
        let property = load_proc(module, b"CM_Get_DevNode_PropertyW\0");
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
const CONNECTED_KEY: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID {
        data1: 0x78c3_4fc8,
        data2: 0x104a,
        data3: 0x4aca,
        data4: [0x9e, 0xa4, 0x52, 0x4d, 0x52, 0x99, 0x6e, 0x57],
    },
    pid: 55,
};

fn read_property(api: &CfgApi, node: DEVNODE, key: &DEVPROPKEY, buf: &mut [u8]) -> Option<usize> {
    let mut property_type = 0u32;
    let mut size = buf.len() as u32;
    let result = unsafe {
        (api.property)(
            node,
            key,
            &mut property_type,
            buf.as_mut_ptr(),
            &mut size,
            0,
        )
    };
    if result != CR_SUCCESS || size == 0 {
        return None;
    }
    Some((size as usize).min(buf.len()))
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

    let mut prop_buf = [0u8; BATTERY_PROPERTY_SIZE];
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

        let Some(len) = read_property(api, node, &BATTERY_KEY, &mut prop_buf) else {
            continue;
        };
        let capacity = prop_buf[0];
        if len == 0 || capacity > 100 {
            continue;
        }

        let name = read_property(api, node, &NAME_KEY, &mut prop_buf)
            .map(|len| utf16_string(&prop_buf[..len]))
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| "蓝牙设备".to_string());
        // 属性缺失时视为在线，交由两轮 miss 机制兜底标记离线。
        let connected = read_property(api, node, &CONNECTED_KEY, &mut prop_buf)
            .map(|_| prop_buf[0] != 0)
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
    use super::utf16_string;
    use crate::win::parse_multi_sz;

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
