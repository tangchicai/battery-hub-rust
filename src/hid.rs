// Windows HID 电量采集（hid.dll + cfgmgr32.dll，零第三方依赖）：
// - ATK 鼠标：BitMouse / Holtek / Compx / NearLink / Hechi / Waizowl
// - 罗技（Logitech）2.4G/USB：HID++ 2.0（0x1004 / 0x1000 / 0x1001 + 0x0005 设备名）
// - QMK / VIA Raw HID（0xFF60:0x0061）：社区 0xA4 (KC_GET_BATTERY) 主动查询与 2.4G 推送被动监听
// - Xbox 手柄 HID 回退：16/17 字节 GIP 输入报告末字节
use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::null_mut;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::device::{Device, Source};
use crate::win::{load_dll, load_proc, parse_multi_sz, wide, GUID, HANDLE};

type BOOL = i32;
type CONFIGRET = u32;

const INVALID_HANDLE_VALUE: isize = -1;
const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const FILE_SHARE_READ: u32 = 0x0000_0001;
const FILE_SHARE_WRITE: u32 = 0x0000_0002;
const OPEN_EXISTING: u32 = 3;
const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
const ERROR_IO_PENDING: u32 = 997;
const WAIT_OBJECT_0: u32 = 0;
const CM_GET_DEVICE_INTERFACE_LIST_PRESENT: u32 = 1;
const HIDP_STATUS_SUCCESS: i32 = 0x0011_0000;

const ATK_VENDOR_ID: u16 = 0x373B;
const LOGITECH_VENDOR_ID: u16 = 0x046D;
const QMK_RAW_USAGE_PAGE: u16 = 0xFF60;
const QMK_RAW_USAGE_ID: u16 = 0x0061;
const QMK_CMD_GET_PROTOCOL_VERSION: u8 = 0x01;
const QMK_CMD_GET_BATTERY: u8 = 0xA4;
const QMK_CMD_UNHANDLED: u8 = 0xFF;

const HIDPP_USAGE_PAGE: u16 = 0xFF00;
const HIDPP_SW_ID: u8 = 0x0A;

const HID_INTERFACE_GUID: GUID = GUID {
    data1: 0x4d1e_55b2,
    data2: 0xf16f,
    data3: 0x11cf,
    data4: [0x88, 0xcb, 0x00, 0x11, 0x11, 0x00, 0x00, 0x30],
};

#[repr(C)]
struct Overlapped {
    internal: usize,
    internal_high: usize,
    offset: u32,
    offset_high: u32,
    h_event: HANDLE,
}

#[repr(C)]
struct HidAttributes {
    size: u32,
    vendor_id: u16,
    product_id: u16,
    version_number: u16,
}

#[repr(C)]
struct HidpCaps {
    usage: u16,
    usage_page: u16,
    input_report_byte_length: u16,
    output_report_byte_length: u16,
    feature_report_byte_length: u16,
    rest: [u8; 246],
}

type CmInterfaceListSize =
    unsafe extern "system" fn(*mut u32, *const GUID, *const u16, u32) -> CONFIGRET;
type CmInterfaceList =
    unsafe extern "system" fn(*const GUID, *const u16, *mut u16, u32, u32) -> CONFIGRET;
type HidGetAttributes = unsafe extern "system" fn(HANDLE, *mut HidAttributes) -> BOOL;
type HidGetPreparsedData = unsafe extern "system" fn(HANDLE, *mut *mut c_void) -> BOOL;
type HidFreePreparsedData = unsafe extern "system" fn(*mut c_void) -> BOOL;
type HidPGetCaps = unsafe extern "system" fn(*mut c_void, *mut HidpCaps) -> i32;
type HidGetString = unsafe extern "system" fn(HANDLE, *mut u16, u32) -> BOOL;
type HidSetFeature = unsafe extern "system" fn(HANDLE, *const u8, u32) -> BOOL;
type HidGetFeature = unsafe extern "system" fn(HANDLE, *mut u8, u32) -> BOOL;
type HidGetInputReport = unsafe extern "system" fn(HANDLE, *mut u8, u32) -> BOOL;

struct WinApi {
    interface_list_size: CmInterfaceListSize,
    interface_list: CmInterfaceList,
    get_attributes: HidGetAttributes,
    get_preparsed_data: HidGetPreparsedData,
    free_preparsed_data: HidFreePreparsedData,
    get_caps: HidPGetCaps,
    get_product_string: HidGetString,
    get_serial_number_string: HidGetString,
    set_feature: HidSetFeature,
    get_feature: HidGetFeature,
    get_input_report: Option<HidGetInputReport>,
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateFileW(
        name: *const u16,
        access: u32,
        share: u32,
        security: *const c_void,
        creation: u32,
        flags: u32,
        template: HANDLE,
    ) -> HANDLE;
    fn ReadFile(
        handle: HANDLE,
        buffer: *mut c_void,
        length: u32,
        read: *mut u32,
        overlapped: *mut Overlapped,
    ) -> BOOL;
    fn WriteFile(
        handle: HANDLE,
        buffer: *const c_void,
        length: u32,
        written: *mut u32,
        overlapped: *mut Overlapped,
    ) -> BOOL;
    fn GetOverlappedResult(
        handle: HANDLE,
        overlapped: *mut Overlapped,
        transferred: *mut u32,
        wait: BOOL,
    ) -> BOOL;
    fn CancelIoEx(handle: HANDLE, overlapped: *mut Overlapped) -> BOOL;
    fn CreateEventW(
        security: *const c_void,
        manual_reset: BOOL,
        initial_state: BOOL,
        name: *const u16,
    ) -> HANDLE;
    fn ResetEvent(event: HANDLE) -> BOOL;
    fn WaitForSingleObject(handle: HANDLE, milliseconds: u32) -> u32;
    fn CloseHandle(handle: HANDLE) -> BOOL;
    fn GetLastError() -> u32;
}

fn api() -> Option<&'static WinApi> {
    static API: OnceLock<Option<WinApi>> = OnceLock::new();
    API.get_or_init(|| unsafe {
        let cfg = load_dll("cfgmgr32.dll");
        let hid = load_dll("hid.dll");
        if cfg.is_null() || hid.is_null() {
            return None;
        }
        let interface_list_size = load_proc(cfg, b"CM_Get_Device_Interface_List_SizeW\0");
        let interface_list = load_proc(cfg, b"CM_Get_Device_Interface_ListW\0");
        let get_attributes = load_proc(hid, b"HidD_GetAttributes\0");
        let get_preparsed_data = load_proc(hid, b"HidD_GetPreparsedData\0");
        let free_preparsed_data = load_proc(hid, b"HidD_FreePreparsedData\0");
        let get_caps = load_proc(hid, b"HidP_GetCaps\0");
        let get_product_string = load_proc(hid, b"HidD_GetProductString\0");
        let get_serial_number_string = load_proc(hid, b"HidD_GetSerialNumberString\0");
        let set_feature = load_proc(hid, b"HidD_SetFeature\0");
        let get_feature = load_proc(hid, b"HidD_GetFeature\0");
        let get_input_report = load_proc(hid, b"HidD_GetInputReport\0");
        if [
            interface_list_size,
            interface_list,
            get_attributes,
            get_preparsed_data,
            free_preparsed_data,
            get_caps,
            get_product_string,
            get_serial_number_string,
            set_feature,
            get_feature,
        ]
        .iter()
        .any(|value| value.is_null())
        {
            return None;
        }
        Some(WinApi {
            interface_list_size: std::mem::transmute(interface_list_size),
            interface_list: std::mem::transmute(interface_list),
            get_attributes: std::mem::transmute(get_attributes),
            get_preparsed_data: std::mem::transmute(get_preparsed_data),
            free_preparsed_data: std::mem::transmute(free_preparsed_data),
            get_caps: std::mem::transmute(get_caps),
            get_product_string: std::mem::transmute(get_product_string),
            get_serial_number_string: std::mem::transmute(get_serial_number_string),
            set_feature: std::mem::transmute(set_feature),
            get_feature: std::mem::transmute(get_feature),
            get_input_report: (!get_input_report.is_null())
                .then(|| std::mem::transmute(get_input_report)),
        })
    })
    .as_ref()
}

fn interface_paths() -> Vec<String> {
    let Some(api) = api() else {
        return Vec::new();
    };
    let mut length = 0u32;
    let result = unsafe {
        (api.interface_list_size)(
            &mut length,
            &HID_INTERFACE_GUID,
            null_mut(),
            CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
        )
    };
    if result != 0 || length == 0 {
        return Vec::new();
    }
    let mut buffer = vec![0u16; length as usize];
    let result = unsafe {
        (api.interface_list)(
            &HID_INTERFACE_GUID,
            null_mut(),
            buffer.as_mut_ptr(),
            length,
            CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
        )
    };
    if result != 0 {
        return Vec::new();
    }
    parse_multi_sz(&buffer)
}

#[derive(Clone, Debug)]
struct Channel {
    path: String,
    usage_page: u16,
    usage: u16,
}

struct BasicInfo {
    vendor_id: u16,
    product_id: u16,
    usage_page: u16,
    usage: u16,
}

struct HidHandle {
    handle: HANDLE,
    event: HANDLE,
    input_len: u16,
    output_len: u16,
    feature_len: u16,
    usage_page: u16,
    usage: u16,
}

impl Drop for HidHandle {
    fn drop(&mut self) {
        unsafe {
            if !self.event.is_null() {
                CloseHandle(self.event);
            }
            if self.handle != INVALID_HANDLE_VALUE as HANDLE && !self.handle.is_null() {
                CloseHandle(self.handle);
            }
        }
    }
}

fn get_string(handle: HANDLE, function: HidGetString, buffer_units: usize) -> String {
    let mut buffer = vec![0u16; buffer_units];
    let ok = unsafe {
        function(
            handle,
            buffer.as_mut_ptr(),
            (buffer.len() * size_of::<u16>()) as u32,
        )
    };
    if ok == 0 {
        return String::new();
    }
    let end = buffer.iter().position(|unit| *unit == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end]).trim().to_string()
}

impl HidHandle {
    fn open(path: &str) -> Option<Self> {
        Self::open_with_access(path, GENERIC_READ | GENERIC_WRITE)
    }

    fn open_query(path: &str) -> Option<Self> {
        Self::open_with_access(path, 0)
    }

    fn open_with_access(path: &str, access: u32) -> Option<Self> {
        let api = api()?;
        let path_wide = wide(path);
        let flags = if access == 0 { 0 } else { FILE_FLAG_OVERLAPPED };
        let handle = unsafe {
            CreateFileW(
                path_wide.as_ptr(),
                access,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null_mut(),
                OPEN_EXISTING,
                flags,
                null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE as HANDLE || handle.is_null() {
            return None;
        }

        let mut preparsed: *mut c_void = null_mut();
        if unsafe { (api.get_preparsed_data)(handle, &mut preparsed) } == 0 || preparsed.is_null() {
            unsafe { CloseHandle(handle) };
            return None;
        }
        let mut caps: HidpCaps = unsafe { zeroed() };
        let caps_result = unsafe { (api.get_caps)(preparsed, &mut caps) };
        unsafe { (api.free_preparsed_data)(preparsed) };
        if caps_result != HIDP_STATUS_SUCCESS {
            unsafe { CloseHandle(handle) };
            return None;
        }

        // 仅查询属性（access == 0）时不创建内核事件对象，减少扫描开销。
        let event = if access == 0 {
            null_mut()
        } else {
            let ev = unsafe { CreateEventW(null_mut(), 0, 0, null_mut()) };
            if ev.is_null() {
                unsafe { CloseHandle(handle) };
                return None;
            }
            ev
        };

        Some(Self {
            handle,
            event,
            input_len: caps.input_report_byte_length,
            output_len: caps.output_report_byte_length,
            feature_len: caps.feature_report_byte_length,
            usage_page: caps.usage_page,
            usage: caps.usage,
        })
    }

    fn basic_info(&self) -> Option<BasicInfo> {
        let api = api()?;
        let mut attributes = HidAttributes {
            size: size_of::<HidAttributes>() as u32,
            vendor_id: 0,
            product_id: 0,
            version_number: 0,
        };
        if unsafe { (api.get_attributes)(self.handle, &mut attributes) } == 0 {
            return None;
        }
        Some(BasicInfo {
            vendor_id: attributes.vendor_id,
            product_id: attributes.product_id,
            usage_page: self.usage_page,
            usage: self.usage,
        })
    }

    fn product_string(&self) -> String {
        api()
            .map(|api| get_string(self.handle, api.get_product_string, 256))
            .unwrap_or_default()
    }

    fn serial_string(&self) -> String {
        api()
            .map(|api| get_string(self.handle, api.get_serial_number_string, 256))
            .unwrap_or_default()
    }

    fn read(&self, timeout_ms: u32) -> Option<Vec<u8>> {
        if self.input_len == 0 || self.event.is_null() {
            return None;
        }
        unsafe {
            ResetEvent(self.event);
            let mut overlapped: Overlapped = zeroed();
            overlapped.h_event = self.event;
            let mut buffer = vec![0u8; self.input_len as usize];
            let mut read = 0u32;
            let ok = ReadFile(
                self.handle,
                buffer.as_mut_ptr() as *mut c_void,
                self.input_len as u32,
                &mut read,
                &mut overlapped,
            );
            if ok == 0 {
                if GetLastError() != ERROR_IO_PENDING {
                    return None;
                }
                if WaitForSingleObject(self.event, timeout_ms) != WAIT_OBJECT_0 {
                    CancelIoEx(self.handle, &mut overlapped);
                    // 等待 IRP 真正取消后再释放栈上 overlapped 与堆缓冲。
                    let mut transferred = 0u32;
                    GetOverlappedResult(self.handle, &mut overlapped, &mut transferred, 1);
                    return None;
                }
                let mut transferred = 0u32;
                if GetOverlappedResult(self.handle, &mut overlapped, &mut transferred, 0) == 0 {
                    return None;
                }
                read = transferred;
            }
            buffer.truncate(read as usize);
            Some(buffer)
        }
    }

    fn get_input_report(&self) -> Option<Vec<u8>> {
        let api = api()?;
        let get_report = api.get_input_report?;
        if self.input_len == 0 {
            return None;
        }
        let mut buffer = vec![0u8; self.input_len as usize];
        for report_id in [0u8, 1u8] {
            buffer[0] = report_id;
            if unsafe { get_report(self.handle, buffer.as_mut_ptr(), buffer.len() as u32) } != 0 {
                return Some(buffer);
            }
        }
        None
    }

    fn write(&self, data: &[u8], timeout_ms: u32) -> bool {
        if self.event.is_null() {
            return false;
        }
        let length = self.output_len.max(data.len() as u16) as usize;
        if length == 0 {
            return false;
        }
        let mut buffer = vec![0u8; length];
        let copy = data.len().min(length);
        buffer[..copy].copy_from_slice(&data[..copy]);
        unsafe {
            ResetEvent(self.event);
            let mut overlapped: Overlapped = zeroed();
            overlapped.h_event = self.event;
            let mut written = 0u32;
            let ok = WriteFile(
                self.handle,
                buffer.as_ptr() as *const c_void,
                buffer.len() as u32,
                &mut written,
                &mut overlapped,
            );
            if ok == 0 {
                if GetLastError() != ERROR_IO_PENDING {
                    return false;
                }
                if WaitForSingleObject(self.event, timeout_ms) != WAIT_OBJECT_0 {
                    CancelIoEx(self.handle, &mut overlapped);
                    let mut transferred = 0u32;
                    GetOverlappedResult(self.handle, &mut overlapped, &mut transferred, 1);
                    return false;
                }
                let mut transferred = 0u32;
                return GetOverlappedResult(self.handle, &mut overlapped, &mut transferred, 0) != 0;
            }
            true
        }
    }

    fn send_feature(&self, data: &[u8]) -> bool {
        let Some(api) = api() else {
            return false;
        };
        let length = self.feature_len.max(data.len() as u16) as usize;
        if length == 0 {
            return false;
        }
        let mut buffer = vec![0u8; length];
        let copy = data.len().min(length);
        buffer[..copy].copy_from_slice(&data[..copy]);
        unsafe { (api.set_feature)(self.handle, buffer.as_ptr(), buffer.len() as u32) != 0 }
    }

    fn get_feature(&self, report_id: u8, length: u16) -> Option<Vec<u8>> {
        let Some(api) = api() else {
            return None;
        };
        let length = self.feature_len.max(length) as usize;
        if length == 0 {
            return None;
        }
        let mut buffer = vec![0u8; length];
        buffer[0] = report_id;
        let ok = unsafe { (api.get_feature)(self.handle, buffer.as_mut_ptr(), buffer.len() as u32) };
        if ok == 0 {
            return None;
        }
        Some(buffer)
    }

    fn drain(&self) {
        for _ in 0..64 {
            if self.read(0).is_none() {
                break;
            }
        }
    }
}

fn is_bluetooth_hid_path(path: &str) -> bool {
    let upper = path.to_ascii_uppercase();
    upper.contains("BTHLE") || upper.contains("BTHENUM") || upper.contains("00001812-")
}

// ============================ ATK 鼠标 ============================

#[derive(Clone, Debug)]
struct AtkDevice {
    key: String,
    name: String,
    product_id: u16,
    channels: Vec<Channel>,
}

fn find_channel(device: &AtkDevice, page: u16, usage: u16) -> Option<&Channel> {
    device
        .channels
        .iter()
        .find(|channel| channel.usage_page == page && channel.usage == usage)
}

fn find_channel_page(device: &AtkDevice, page: u16) -> Option<&Channel> {
    device.channels.iter().find(|channel| channel.usage_page == page)
}

fn pad64(prefix: &[u8]) -> [u8; 64] {
    let mut value = [0u8; 64];
    let copy = prefix.len().min(64);
    value[..copy].copy_from_slice(&prefix[..copy]);
    value
}

fn bitmouse_request(command: u8) -> [u8; 64] {
    let mut value = [0u8; 64];
    value[0] = 0x08;
    value[2] = 0x72;
    value[3] = 0x02;
    value[5] = 0x01;
    value[6] = command;
    value[7] = 0x01;
    value[1] = value[2..].iter().fold(0u32, |sum, byte| sum + u32::from(*byte)) as u8;
    value
}

fn parse_bitmouse(frame: &[u8], command: u8) -> Option<u8> {
    if frame.len() < 8 || frame[5] != command || frame[2] == 0xff || frame[2] == 0x02 {
        return None;
    }
    Some(frame[7])
}

fn read_bitmouse(channel: &Channel) -> Option<u8> {
    let handle = HidHandle::open(&channel.path)?;
    handle.drain();
    if !handle.write(&bitmouse_request(0x07), 300) {
        return None;
    }
    let deadline = Instant::now() + Duration::from_millis(900);
    while Instant::now() < deadline {
        if let Some(frame) = handle.read(100) {
            if let Some(level) = parse_bitmouse(&frame, 0x07) {
                if level > 0 && level <= 100 {
                    return Some(level);
                }
            }
        }
    }
    None
}

enum HoltekReply {
    Reading(u8),
    Offline,
}

fn parse_holtek(frame: &[u8]) -> Option<HoltekReply> {
    if frame.len() < 9 || frame[0] != 0x82 {
        return None;
    }
    if frame.len() >= 10 && frame[9] == 0 {
        return Some(HoltekReply::Offline);
    }
    let level = frame[8] & 0x7f;
    if level == 0 || level > 100 {
        return Some(HoltekReply::Offline);
    }
    Some(HoltekReply::Reading(level))
}

fn read_holtek(channel: &Channel) -> Option<u8> {
    let handle = HidHandle::open(&channel.path)?;
    handle.drain();
    if !handle.send_feature(&[0x00, 0x82, 0, 0, 0, 0, 0, 0, 0]) {
        return None;
    }
    let deadline = Instant::now() + Duration::from_millis(1600);
    while Instant::now() < deadline {
        if let Some(frame) = handle.read(100) {
            match parse_holtek(&frame) {
                Some(HoltekReply::Reading(level)) => return Some(level),
                Some(HoltekReply::Offline) => return None,
                None => {}
            }
        }
    }
    None
}

const COMPX_BATTERY_REQUEST: [u8; 17] = [0x08, 0x04, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x49];
const COMPX_STATUS_REQUEST: [u8; 17] = [0x08, 0x03, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x4a];

fn parse_compx_frame(frame: &[u8]) -> Option<u8> {
    if frame.len() < 10 {
        return None;
    }
    if frame[0] == 0x08 && frame[1] == 0x04 {
        let level = frame[6];
        if level > 0 && level <= 100 {
            return Some(level);
        }
    }
    if frame[0] == 0x09 && frame[1] == 0x04 {
        let level = frame[6] & 0x7f;
        if level > 0 && level <= 100 {
            return Some(level);
        }
    }
    None
}

fn parse_compx_status(frame: &[u8]) -> Option<bool> {
    if frame.len() < 17 || (frame[0] != 0x08 && frame[0] != 0x09) || frame[1] != 0x03 || frame[6] > 1 {
        return None;
    }
    let sum: u32 = frame[..16].iter().map(|byte| u32::from(*byte)).sum();
    if ((0x55u32.wrapping_sub(sum)) & 0xff) as u8 != frame[16] {
        return None;
    }
    Some(frame[6] == 1)
}

fn read_compx_input(channel: &Channel) -> Option<u8> {
    let handle = HidHandle::open(&channel.path)?;
    handle.drain();
    let start = Instant::now();
    let deadline = start + Duration::from_secs(4);
    let mut next_poke = start;
    let mut pokes = 0;
    let mut connected: Option<bool> = None;
    let mut off_in_a_row = 0;

    while Instant::now() < deadline {
        let now = Instant::now();
        if now >= next_poke {
            handle.write(&COMPX_STATUS_REQUEST, 300);
            if connected == Some(true) || (connected.is_none() && pokes > 0) {
                handle.write(&COMPX_BATTERY_REQUEST, 300);
            }
            pokes += 1;
            next_poke = now + Duration::from_millis(500);
        }
        if let Some(frame) = handle.read(100) {
            if let Some(level) = parse_compx_frame(&frame) {
                return Some(level);
            }
            if let Some(status) = parse_compx_status(&frame) {
                if status {
                    if connected != Some(true) {
                        next_poke = Instant::now();
                    }
                    connected = Some(true);
                    off_in_a_row = 0;
                } else {
                    connected = Some(false);
                    off_in_a_row += 1;
                    if off_in_a_row >= 2 {
                        return None;
                    }
                }
            }
        }
    }
    None
}

fn compx_feature_answer(handle: &HidHandle, request: &[u8]) -> Option<Vec<u8>> {
    if !handle.send_feature(request) {
        return None;
    }
    for _ in 0..4 {
        std::thread::sleep(Duration::from_millis(120));
        if let Some(answer) = handle.get_feature(0x08, 17) {
            if answer.len() >= request.len() && answer[..request.len()] != request[..] {
                return Some(answer);
            }
        }
    }
    None
}

fn read_compx_feature(channel: &Channel) -> Option<u8> {
    let handle = HidHandle::open(&channel.path)?;
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut off_in_a_row = 0;
    while Instant::now() < deadline {
        if let Some(status_frame) = compx_feature_answer(&handle, &COMPX_STATUS_REQUEST) {
            match parse_compx_status(&status_frame) {
                Some(false) => {
                    off_in_a_row += 1;
                    if off_in_a_row >= 2 {
                        return None;
                    }
                }
                _ => {
                    off_in_a_row = 0;
                    if let Some(battery_frame) = compx_feature_answer(&handle, &COMPX_BATTERY_REQUEST) {
                        if let Some(level) = parse_compx_frame(&battery_frame) {
                            return Some(level);
                        }
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    None
}

#[derive(Clone, Copy)]
enum TableModel {
    NearLink,
    Hechi,
    Waizowl,
}

fn table_model(device: &AtkDevice) -> Option<TableModel> {
    let pid = device.product_id;
    if matches!(pid, 0x108b | 0x108c | 0x1179 | 0x11b5 | 0x1156)
        && (find_channel_page(device, 0xffb1).is_some() || find_channel_page(device, 0xffb2).is_some())
    {
        return Some(TableModel::NearLink);
    }
    if matches!(pid, 0x1147 | 0x1148 | 0x1196) && find_channel(device, 0xffa0, 2).is_some() {
        return Some(TableModel::Hechi);
    }
    if matches!(pid, 0x1282 | 0x1283) && find_channel(device, 0xff02, 2).is_some() {
        return Some(TableModel::Waizowl);
    }
    None
}

enum StepResult {
    Reading(u8),
    Offline,
    Empty,
}

fn parse_nearlink(frame: &[u8]) -> Option<StepResult> {
    if frame.len() < 10 || frame[1] != 0x01 || frame[2] != 0x00 {
        return None;
    }
    let level = frame[8];
    if level == 0 || level > 100 {
        return Some(StepResult::Offline);
    }
    Some(StepResult::Reading(level))
}

fn parse_hechi_wake(frame: &[u8]) -> Option<StepResult> {
    if frame.len() < 5 || frame[0] != 0x0b || frame[1] != 0x14 {
        return None;
    }
    if frame[4] == 0 {
        Some(StepResult::Offline)
    } else {
        Some(StepResult::Empty)
    }
}

fn parse_hechi_info(frame: &[u8]) -> Option<StepResult> {
    if frame.len() < 19 || frame[0] != 0x0b || frame[1] != 0x13 {
        return None;
    }
    let level = frame[18];
    if !(1..=100).contains(&level) {
        return None;
    }
    Some(StepResult::Reading(level))
}

fn parse_waizowl(frame: &[u8]) -> Option<StepResult> {
    if frame.len() < 7 || frame[0] != 0x02 || frame[3] != 0x01 {
        return None;
    }
    if frame[6] == 2 {
        return Some(StepResult::Offline);
    }
    let level = frame[5];
    if !(1..=100).contains(&level) {
        return None;
    }
    Some(StepResult::Reading(level))
}

fn read_table_output(
    channel: &Channel,
    request: &[u8],
    parser: fn(&[u8]) -> Option<StepResult>,
    timeout_ms: u64,
) -> Option<StepResult> {
    let handle = HidHandle::open(&channel.path)?;
    handle.drain();
    if !handle.write(request, 300) {
        return None;
    }
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    while Instant::now() < deadline {
        if let Some(frame) = handle.read(100) {
            if let Some(result) = parser(&frame) {
                return Some(result);
            }
        }
    }
    None
}

fn read_table_feature(
    channel: &Channel,
    request: &[u8],
    report_id: u8,
    parser: fn(&[u8]) -> Option<StepResult>,
) -> Option<StepResult> {
    let handle = HidHandle::open(&channel.path)?;
    if !handle.send_feature(request) {
        return None;
    }
    for _ in 0..6 {
        std::thread::sleep(Duration::from_millis(80));
        let Some(answer) = handle.get_feature(report_id, 64) else {
            continue;
        };
        if answer.len() >= request.len() && answer[..request.len()] == request[..] {
            continue;
        }
        if let Some(result) = parser(&answer) {
            return Some(result);
        }
    }
    None
}

fn read_table(device: &AtkDevice, model: TableModel) -> Option<u8> {
    match model {
        TableModel::NearLink => {
            let channel = find_channel_page(device, 0xffb1)
                .or_else(|| find_channel_page(device, 0xffb2))?;
            match read_table_output(
                channel,
                &pad64(&[0x05, 0x01, 0x00, 0x1a]),
                parse_nearlink,
                1200,
            )? {
                StepResult::Reading(level) => Some(level),
                _ => None,
            }
        }
        TableModel::Hechi => {
            let channel = find_channel(device, 0xffa0, 2)?;
            match read_table_output(channel, &pad64(&[0x0b, 0x14]), parse_hechi_wake, 600)? {
                StepResult::Offline | StepResult::Reading(_) => return None,
                StepResult::Empty => {}
            }
            match read_table_output(channel, &pad64(&[0x0b, 0x13]), parse_hechi_info, 1200)? {
                StepResult::Reading(level) => Some(level),
                _ => None,
            }
        }
        TableModel::Waizowl => {
            let channel = find_channel(device, 0xff02, 2)?;
            match read_table_feature(
                channel,
                &pad64(&[0x02, 0x0e, 0x81, 0x01]),
                0x02,
                parse_waizowl,
            )? {
                StepResult::Reading(level) => Some(level),
                _ => None,
            }
        }
    }
}

fn read_atk(device: &AtkDevice) -> Option<u8> {
    if let Some(model) = table_model(device) {
        if let Some(level) = read_table(device, model) {
            return Some(level);
        }
    }
    if let Some(channel) = find_channel(device, 0xff05, 1) {
        if let Some(level) = read_bitmouse(channel) {
            return Some(level);
        }
    }
    if matches!(device.product_id, 0x10f0 | 0x10f1 | 0x1178) {
        if let Some(channel) = find_channel(device, 0xff10, 1) {
            if let Some(level) = read_holtek(channel) {
                return Some(level);
            }
        }
    }
    if find_channel(device, 0xff02, 2).is_some() && find_channel(device, 0xff04, 2).is_some() {
        if let Some(channel) = find_channel(device, 0xff02, 2) {
            if let Some(level) = read_compx_input(channel) {
                return Some(level);
            }
            if let Some(level) = read_compx_feature(channel) {
                return Some(level);
            }
        }
    }
    None
}

// ============================ 罗技 HID++ 2.0 ============================

struct LogiEndpoint {
    key: String,
    product_id: u16,
    product: String,
    path: String,
    is_long: bool,
}

fn hidpp_exchange(
    handle: &HidHandle,
    is_long: bool,
    dev_idx: u8,
    feat_idx: u8,
    func: u8,
    params: &[u8],
) -> Option<Vec<u8>> {
    let (report_id, len) = if is_long { (0x11u8, 20usize) } else { (0x10u8, 7usize) };
    let mut req = vec![0u8; len];
    req[0] = report_id;
    req[1] = dev_idx;
    req[2] = feat_idx;
    req[3] = ((func & 0x0F) << 4) | (HIDPP_SW_ID & 0x0F);
    let max_params = len.saturating_sub(4).min(params.len());
    req[4..4 + max_params].copy_from_slice(&params[..max_params]);

    if !handle.write(&req, 150) {
        return None;
    }
    let deadline = Instant::now() + Duration::from_millis(150);
    while Instant::now() < deadline {
        let Some(frame) = handle.read(60) else {
            continue;
        };
        if frame.len() < 7 || (frame[0] != 0x10 && frame[0] != 0x11) || frame[1] != dev_idx {
            continue;
        }
        // HID++ 1.0 错误（0x8F）或 HID++ 2.0 错误（0xFF）立即结束，不空等超时。
        if frame[2] == 0x8F || frame[2] == 0xFF {
            return Some(frame);
        }
        if frame[2] == feat_idx && frame[3] == req[3] {
            return Some(frame);
        }
    }
    None
}

fn hidpp_feature_index(
    handle: &HidHandle,
    is_long: bool,
    dev_idx: u8,
    feature_id: u16,
) -> Option<Option<u8>> {
    let hi = (feature_id >> 8) as u8;
    let lo = (feature_id & 0xFF) as u8;
    let resp = hidpp_exchange(handle, is_long, dev_idx, 0x00, 0x00, &[hi, lo, 0])?;
    if resp[2] == 0x8F || resp[2] == 0xFF {
        return None; // 设备不在线或不支持 HID++ 2.0
    }
    let idx = resp[4];
    Some((idx != 0).then_some(idx))
}

fn parse_hidpp_unified_battery(resp: &[u8]) -> Option<u8> {
    if resp.len() < 7 {
        return None;
    }
    let soc = resp[4];
    if (1..=100).contains(&soc) {
        return Some(soc);
    }
    // 部分仅支持分档电量的设备 state_of_charge 为 0，改读 level 位掩码。
    let flags = resp[5];
    if flags & 0x08 != 0 {
        Some(95)
    } else if flags & 0x04 != 0 {
        Some(60)
    } else if flags & 0x02 != 0 {
        Some(25)
    } else if flags & 0x01 != 0 {
        Some(10)
    } else {
        None
    }
}

fn parse_hidpp_battery_status(resp: &[u8]) -> Option<u8> {
    if resp.len() < 5 {
        return None;
    }
    let level = resp[4];
    (1..=100).contains(&level).then_some(level)
}

fn hidpp_voltage_percent(mv: u16) -> Option<u8> {
    // 锂电（G Pro / G502 / G903 等，参考 Linux hid-logitech-hidpp.c 放电曲线）
    if (2500..=4500).contains(&mv) {
        const TABLE: [(u16, u8); 11] = [
            (4186, 100),
            (4067, 90),
            (3989, 80),
            (3922, 70),
            (3859, 60),
            (3811, 50),
            (3778, 40),
            (3751, 30),
            (3717, 20),
            (3671, 10),
            (3500, 1),
        ];
        for (v, pct) in TABLE {
            if mv >= v {
                return Some(pct);
            }
        }
        return Some(1);
    }
    // 单节 AA 电池（如 G304 / G305，约 1050..1500 mV）
    if (900..=1700).contains(&mv) {
        let clamped = mv.clamp(1050, 1500);
        let pct = ((u32::from(clamped - 1050) * 99) / 450 + 1).min(100) as u8;
        return Some(pct);
    }
    None
}

fn parse_hidpp_voltage(resp: &[u8]) -> Option<u8> {
    if resp.len() < 6 {
        return None;
    }
    let mv = u16::from_be_bytes([resp[4], resp[5]]);
    hidpp_voltage_percent(mv)
}

fn hidpp_device_name(handle: &HidHandle, is_long: bool, dev_idx: u8) -> Option<String> {
    let feat = hidpp_feature_index(handle, is_long, dev_idx, 0x0005)??;
    let count_resp = hidpp_exchange(handle, is_long, dev_idx, feat, 0x00, &[])?;
    if count_resp[2] == 0x8F || count_resp[2] == 0xFF {
        return None;
    }
    let total = (count_resp[4] as usize).min(64);
    if total == 0 {
        return None;
    }
    let chunk_cap = if is_long { 16 } else { 3 };
    let mut bytes = Vec::with_capacity(total);
    let mut offset = 0usize;
    while offset < total {
        let resp = hidpp_exchange(handle, is_long, dev_idx, feat, 0x01, &[offset as u8])?;
        if resp[2] == 0x8F || resp[2] == 0xFF {
            break;
        }
        let avail = resp.len().saturating_sub(4).min(chunk_cap);
        let take = avail.min(total - offset);
        if take == 0 {
            break;
        }
        bytes.extend_from_slice(&resp[4..4 + take]);
        offset += take;
    }
    let name = String::from_utf8_lossy(&bytes)
        .trim_matches(|c: char| c == '\0' || c.is_whitespace())
        .to_string();
    (!name.is_empty()).then_some(name)
}

fn read_logi_slot(
    handle: &HidHandle,
    is_long: bool,
    dev_idx: u8,
) -> Option<(u8, &'static str, Option<String>)> {
    // 1. Unified Battery (0x1004, func 1 = get_status)
    match hidpp_feature_index(handle, is_long, dev_idx, 0x1004) {
        None => return None, // 槽位空 / 休眠 / 非 HID++ 2.0
        Some(Some(feat)) => {
            if let Some(resp) = hidpp_exchange(handle, is_long, dev_idx, feat, 0x01, &[]) {
                if resp[2] != 0x8F && resp[2] != 0xFF {
                    if let Some(level) = parse_hidpp_unified_battery(&resp) {
                        let name = hidpp_device_name(handle, is_long, dev_idx);
                        return Some((level, "0x1004", name));
                    }
                }
            }
        }
        Some(None) => {}
    }

    // 2. Battery Level Status (0x1000, func 0 = get_battery_level_status)
    if let Some(Some(feat)) = hidpp_feature_index(handle, is_long, dev_idx, 0x1000) {
        if let Some(resp) = hidpp_exchange(handle, is_long, dev_idx, feat, 0x00, &[]) {
            if resp[2] != 0x8F && resp[2] != 0xFF {
                if let Some(level) = parse_hidpp_battery_status(&resp) {
                    let name = hidpp_device_name(handle, is_long, dev_idx);
                    return Some((level, "0x1000", name));
                }
            }
        }
    }

    // 3. Battery Voltage (0x1001, func 0 = get_battery_voltage)
    if let Some(Some(feat)) = hidpp_feature_index(handle, is_long, dev_idx, 0x1001) {
        if let Some(resp) = hidpp_exchange(handle, is_long, dev_idx, feat, 0x00, &[]) {
            if resp[2] != 0x8F && resp[2] != 0xFF {
                if let Some(level) = parse_hidpp_voltage(&resp) {
                    let name = hidpp_device_name(handle, is_long, dev_idx);
                    return Some((level, "0x1001", name));
                }
            }
        }
    }

    None
}

fn scan_logitech_endpoint(ep: &LogiEndpoint, out: &mut Vec<Device>) {
    let Some(handle) = HidHandle::open(&ep.path) else {
        return;
    };
    handle.drain();

    // 先尝试直连设备（0xFF，USB 充电/直连 Lightspeed）；失败再扫描接收器槽位 1..=6。
    let mut found_direct = false;
    if let Some((level, _feat, hid_name)) = read_logi_slot(&handle, ep.is_long, 0xFF) {
        found_direct = true;
        let name = hid_name
            .or_else(|| (!ep.product.is_empty()).then(|| ep.product.clone()))
            .unwrap_or_else(|| format!("罗技设备 ({:04X})", ep.product_id));
        out.push(Device {
            id: format!("logi:{}:ff", ep.key),
            name,
            capacity: level,
            connected: true,
            has_reading: true,
            source: Source::Logitech,
        });
    }
    if found_direct {
        return;
    }

    for slot in 1..=6u8 {
        if let Some((level, _feat, hid_name)) = read_logi_slot(&handle, ep.is_long, slot) {
            let name = hid_name
                .or_else(|| (!ep.product.is_empty()).then(|| ep.product.clone()))
                .unwrap_or_else(|| format!("罗技设备 #{slot}"));
            out.push(Device {
                id: format!("logi:{}:{slot}", ep.key),
                name,
                capacity: level,
                connected: true,
                has_reading: true,
                source: Source::Logitech,
            });
        }
    }
}

// ============================ QMK / VIA Raw HID ============================

struct QmkEndpoint {
    key: String,
    vendor_id: u16,
    product_id: u16,
    name: String,
    path: String,
}

#[derive(Debug, PartialEq, Eq)]
enum QmkReply {
    Battery {
        percent: u8,
        mv: u16,
        charging: u8,
    },
    Unhandled,
}

/// 解析 QMK Raw HID 的 0xA4 (KC_GET_BATTERY) 响应包。
/// Windows ReadFile 会在无编号报告前附加 1 字节 Report ID (0x00)。
fn parse_qmk_battery(frame: &[u8]) -> Option<QmkReply> {
    let payload = if frame.len() >= 3 && frame[0] == 0x00 {
        &frame[1..]
    } else {
        frame
    };
    if payload.len() < 2 {
        return None;
    }
    if payload[0] == QMK_CMD_UNHANDLED {
        return Some(QmkReply::Unhandled);
    }
    if payload[0] != QMK_CMD_GET_BATTERY {
        return None;
    }
    let percent = payload[1];
    if percent > 100 {
        return None;
    }
    let mv = if payload.len() >= 4 {
        u16::from_le_bytes([payload[2], payload[3]])
    } else {
        0
    };
    let charging = payload.get(4).copied().unwrap_or(0);
    // 防止只原样回显请求（[0xA4, 0, 0, 0, ...]）的设备误判为 0% 电量。
    if percent == 0 && mv < 2500 {
        return None;
    }
    Some(QmkReply::Battery {
        percent,
        mv,
        charging,
    })
}

fn read_qmk_battery(ep: &QmkEndpoint) -> Option<QmkReply> {
    let handle = HidHandle::open(&ep.path)?;

    // 1. 先检查缓冲区中是否已有 2.4G 固件主动推送的 0xA4 电量帧。
    let mut passive: Option<QmkReply> = None;
    for _ in 0..16 {
        let Some(frame) = handle.read(0) else {
            break;
        };
        if let Some(reply @ QmkReply::Battery { .. }) = parse_qmk_battery(&frame) {
            passive = Some(reply);
        }
    }
    if passive.is_some() {
        return passive;
    }

    // 2. 主动发送安全的只读探测命令 0xA4（标准原厂 VIA 固件只会返回 0xFF unhandled，无副作用）。
    let out_len = (handle.output_len as usize).clamp(33, 65);
    let mut req = vec![0u8; out_len];
    req[0] = 0x00; // Report ID
    req[1] = QMK_CMD_GET_BATTERY;
    if !handle.write(&req, 150) {
        return None;
    }

    let deadline = Instant::now() + Duration::from_millis(180);
    while Instant::now() < deadline {
        if let Some(frame) = handle.read(50) {
            if let Some(reply) = parse_qmk_battery(&frame) {
                return Some(reply);
            }
        }
    }
    None
}

// ============================ 单次遍历统一扫描 ============================

struct Discovered {
    atk: Vec<AtkDevice>,
    logi: Vec<LogiEndpoint>,
    qmk: Vec<QmkEndpoint>,
}

fn discover_hid_devices() -> Discovered {
    let mut atk_map: HashMap<String, AtkDevice> = HashMap::new();
    let mut logi_map: HashMap<String, LogiEndpoint> = HashMap::new();
    let mut qmk_map: HashMap<String, QmkEndpoint> = HashMap::new();

    for path in interface_paths() {
        let Some(handle) = HidHandle::open_query(&path) else {
            continue;
        };
        let Some(info) = handle.basic_info() else {
            continue;
        };

        if info.vendor_id == ATK_VENDOR_ID {
            let product = handle.product_string();
            let serial = handle.serial_string();
            let key = format!("{:04x}:{:04x}:{serial}", info.vendor_id, info.product_id);
            let entry = atk_map.entry(key.clone()).or_insert_with(|| AtkDevice {
                key,
                name: if product.is_empty() {
                    format!("ATK 鼠标 ({:04X}:{:04X})", info.vendor_id, info.product_id)
                } else {
                    product
                },
                product_id: info.product_id,
                channels: Vec::new(),
            });
            if !entry.channels.iter().any(|existing| existing.path == path) {
                entry.channels.push(Channel {
                    path,
                    usage_page: info.usage_page,
                    usage: info.usage,
                });
            }
        } else if info.vendor_id == LOGITECH_VENDOR_ID
            && info.usage_page == HIDPP_USAGE_PAGE
            && matches!(info.usage, 0x0001 | 0x0002)
            && !is_bluetooth_hid_path(&path)
        {
            let is_long = info.usage == 0x0002 && handle.output_len >= 20 && handle.input_len >= 20;
            let is_short = info.usage == 0x0001 && handle.output_len >= 7 && handle.input_len >= 7;
            if !is_long && !is_short {
                continue;
            }
            let serial = handle.serial_string();
            let key = format!("{:04x}:{serial}", info.product_id);
            // 优先保留长报文通道（0x0002），长短报文均能覆盖 HID++ 2.0 查询。
            let should_insert = match logi_map.get(&key) {
                None => true,
                Some(existing) => !existing.is_long && is_long,
            };
            if should_insert {
                let product = handle.product_string();
                logi_map.insert(
                    key.clone(),
                    LogiEndpoint {
                        key,
                        product_id: info.product_id,
                        product,
                        path,
                        is_long,
                    },
                );
            }
        } else if info.usage_page == QMK_RAW_USAGE_PAGE && info.usage == QMK_RAW_USAGE_ID {
            let serial = handle.serial_string();
            let key = format!("{:04x}:{:04x}:{serial}", info.vendor_id, info.product_id);
            if !qmk_map.contains_key(&key) {
                let product = handle.product_string();
                let name = if product.is_empty() {
                    format!("QMK/VIA 键盘 ({:04X}:{:04X})", info.vendor_id, info.product_id)
                } else {
                    product
                };
                qmk_map.insert(
                    key.clone(),
                    QmkEndpoint {
                        key,
                        vendor_id: info.vendor_id,
                        product_id: info.product_id,
                        name,
                        path,
                    },
                );
            }
        }
    }

    let mut atk: Vec<_> = atk_map.into_values().collect();
    atk.sort_by(|a, b| a.name.cmp(&b.name).then(a.key.cmp(&b.key)));
    let mut logi: Vec<_> = logi_map.into_values().collect();
    logi.sort_by(|a, b| a.key.cmp(&b.key));
    let mut qmk: Vec<_> = qmk_map.into_values().collect();
    qmk.sort_by(|a, b| a.name.cmp(&b.name).then(a.key.cmp(&b.key)));

    Discovered { atk, logi, qmk }
}

pub fn scan() -> Vec<Device> {
    let discovered = discover_hid_devices();
    let mut devices = Vec::new();

    for atk in discovered.atk {
        let id = format!("atk:{}", atk.key);
        let name = atk.name.clone();
        match read_atk(&atk) {
            Some(level) => devices.push(Device {
                id,
                name,
                capacity: level,
                connected: true,
                has_reading: true,
                source: Source::Atk,
            }),
            None => devices.push(Device {
                id,
                name,
                capacity: 0,
                connected: false,
                has_reading: false,
                source: Source::Atk,
            }),
        }
    }

    for ep in &discovered.logi {
        scan_logitech_endpoint(ep, &mut devices);
    }

    for ep in &discovered.qmk {
        if let Some(QmkReply::Battery { percent, .. }) = read_qmk_battery(ep) {
            devices.push(Device {
                id: format!("qmk:{}", ep.key),
                name: ep.name.clone(),
                capacity: percent,
                connected: true,
                has_reading: true,
                source: Source::Qmk,
            });
        }
    }

    devices
}

// ============================ Xbox HID 回退 ============================

/// Xbox 手柄的 HID 输入报告。原生 16/17 字节报告最后一个字节是电池强度。
pub fn xbox_hid_report() -> Option<(String, Vec<u8>)> {
    for path in interface_paths() {
        let Some(query) = HidHandle::open_query(&path) else {
            continue;
        };
        let Some(info) = query.basic_info() else {
            continue;
        };
        if info.vendor_id != 0x045e || info.usage_page != 0x0001 || info.usage != 0x0005 {
            continue;
        }
        drop(query);
        let Some(handle) = HidHandle::open(&path)
            .or_else(|| HidHandle::open_with_access(&path, GENERIC_READ))
        else {
            continue;
        };
        handle.drain();
        if let Some(report) = handle.read(1200).or_else(|| handle.get_input_report()) {
            if !report.is_empty() {
                return Some((path, report));
            }
        }
    }
    None
}

pub fn xbox_hid_battery() -> Option<u8> {
    let (_, report) = xbox_hid_report()?;
    xbox_report_level(&report)
}

fn xbox_report_level(report: &[u8]) -> Option<u8> {
    if report.len() < 16 {
        return None;
    }
    let flags = *report.last()?;
    Some(match flags & 0x03 {
        0 => 10,
        1 => 40,
        2 => 70,
        _ => 100,
    })
}

// ============================ 诊断输出 ============================

pub fn logitech_diagnose() -> Vec<String> {
    let discovered = discover_hid_devices();
    if discovered.logi.is_empty() {
        return vec!["未发现罗技 HID++ 2.0 接口（046D / page=FF00）".to_string()];
    }
    let mut lines = Vec::new();
    for ep in &discovered.logi {
        let mode = if ep.is_long { "long(0x11)" } else { "short(0x10)" };
        let Some(handle) = HidHandle::open(&ep.path) else {
            lines.push(format!("{:04X} {mode} 打开失败: {}", ep.product_id, ep.path));
            continue;
        };
        handle.drain();
        let mut hit = false;
        for idx in [0xFFu8, 1, 2, 3, 4, 5, 6] {
            if let Some((level, feat, name)) = read_logi_slot(&handle, ep.is_long, idx) {
                hit = true;
                lines.push(format!(
                    "{:04X} {mode} idx=0x{:02X} feat={feat} battery={level}% name={}",
                    ep.product_id,
                    idx,
                    name.unwrap_or_else(|| ep.product.clone())
                ));
                if idx == 0xFF {
                    break;
                }
            }
        }
        if !hit {
            lines.push(format!(
                "{:04X} {mode} 无在线电池设备（可能休眠或仅蓝牙连接）",
                ep.product_id
            ));
        }
    }
    lines
}

pub fn qmk_diagnose() -> Vec<String> {
    let discovered = discover_hid_devices();
    if discovered.qmk.is_empty() {
        return vec!["未发现 QMK/VIA Raw HID 接口（page=FF60 usage=0061）".to_string()];
    }
    let mut lines = Vec::new();
    for ep in &discovered.qmk {
        let via_ver = query_via_protocol_version(&ep.path)
            .map(|v| format!("0x{v:04X}"))
            .unwrap_or_else(|| "none".to_string());
        let bat = match read_qmk_battery(ep) {
            Some(QmkReply::Battery {
                percent,
                mv,
                charging,
            }) => format!("{percent}% ({mv}mV, charging={charging})"),
            Some(QmkReply::Unhandled) => {
                "unhandled(0xFF) — 原厂 VIA 固件未实现电量查询指令".to_string()
            }
            None => "no-reply — 设备未响应 0xA4 探测（可能为原厂固件或 2.4G 未转发 Raw HID）"
                .to_string(),
        };
        lines.push(format!(
            "{:04X}:{:04X}  {}  via_proto={via_ver}  0xA4={bat}",
            ep.vendor_id, ep.product_id, ep.name
        ));
    }
    lines
}

fn query_via_protocol_version(path: &str) -> Option<u16> {
    let handle = HidHandle::open(path)?;
    handle.drain();
    let out_len = (handle.output_len as usize).clamp(33, 65);
    let mut req = vec![0u8; out_len];
    req[0] = 0x00;
    req[1] = QMK_CMD_GET_PROTOCOL_VERSION;
    if !handle.write(&req, 150) {
        return None;
    }
    let deadline = Instant::now() + Duration::from_millis(180);
    while Instant::now() < deadline {
        if let Some(frame) = handle.read(50) {
            let payload = if frame.len() >= 4 && frame[0] == 0x00 {
                &frame[1..]
            } else {
                &frame[..]
            };
            if payload.len() >= 3 && payload[0] == QMK_CMD_GET_PROTOCOL_VERSION {
                return Some(u16::from_be_bytes([payload[1], payload[2]]));
            }
        }
    }
    None
}

/// 诊断用：列出当前系统所有可打开的 HID 接口及其 usage。
pub fn debug_interfaces() -> Vec<String> {
    let mut lines = Vec::new();
    for path in interface_paths() {
        let Some(handle) = HidHandle::open_query(&path) else {
            continue;
        };
        let Some(info) = handle.basic_info() else {
            continue;
        };
        let product = handle.product_string();
        lines.push(format!(
            "{:04X}:{:04X}\tpage={:04X}\tusage={:04X}\t{}\t{}",
            info.vendor_id,
            info.product_id,
            info.usage_page,
            info.usage,
            if product.is_empty() { "(无名称)" } else { &product },
            path
        ));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_bitmouse_request() {
        let request = bitmouse_request(0x07);
        assert_eq!(request.len(), 64);
        assert_eq!(request[0], 0x08);
        assert_eq!(request[2], 0x72);
        assert_eq!(request[6], 0x07);
        let sum: u32 = request[2..].iter().map(|byte| u32::from(*byte)).sum();
        assert_eq!(request[1], sum as u8);
    }

    #[test]
    fn parses_bitmouse_reply() {
        let mut frame = vec![0u8; 8];
        frame[2] = 1;
        frame[5] = 0x07;
        frame[7] = 82;
        assert_eq!(parse_bitmouse(&frame, 0x07), Some(82));
        frame[2] = 0xff;
        assert_eq!(parse_bitmouse(&frame, 0x07), None);
    }

    #[test]
    fn parses_holtek_reply() {
        let mut frame = vec![0u8; 10];
        frame[0] = 0x82;
        frame[8] = 65;
        frame[9] = 1;
        assert!(matches!(parse_holtek(&frame), Some(HoltekReply::Reading(65))));
        frame[9] = 0;
        assert!(matches!(parse_holtek(&frame), Some(HoltekReply::Offline)));
    }

    #[test]
    fn parses_compx_status_checksum() {
        let mut frame = vec![0u8; 17];
        frame[0] = 0x08;
        frame[1] = 0x03;
        frame[6] = 1;
        let sum: u32 = frame[..16].iter().map(|byte| u32::from(*byte)).sum();
        frame[16] = ((0x55 - sum) & 0xff) as u8;
        assert_eq!(parse_compx_status(&frame), Some(true));
        frame[16] ^= 1;
        assert_eq!(parse_compx_status(&frame), None);
    }

    #[test]
    fn parses_xbox_hid_battery_last_byte() {
        let mut report = vec![0u8; 17];
        report[16] = 0;
        assert_eq!(xbox_report_level(&report), Some(10));
        report[16] = 1;
        assert_eq!(xbox_report_level(&report), Some(40));
        report[16] = 2;
        assert_eq!(xbox_report_level(&report), Some(70));
        report[16] = 3;
        assert_eq!(xbox_report_level(&report), Some(100));
        assert_eq!(xbox_report_level(&report[..16]), Some(10));
        assert_eq!(xbox_report_level(&report[..15]), None);
    }

    #[test]
    fn parses_table_frames() {
        let mut near = vec![0u8; 10];
        near[1] = 1;
        near[8] = 77;
        assert!(matches!(parse_nearlink(&near), Some(StepResult::Reading(77))));

        let mut hechi = vec![0u8; 19];
        hechi[0] = 0x0b;
        hechi[1] = 0x13;
        hechi[18] = 44;
        assert!(matches!(parse_hechi_info(&hechi), Some(StepResult::Reading(44))));

        let mut wai = vec![0u8; 7];
        wai[0] = 0x02;
        wai[3] = 0x01;
        wai[5] = 55;
        assert!(matches!(parse_waizowl(&wai), Some(StepResult::Reading(55))));
    }

    #[test]
    fn parses_logitech_hidpp_battery() {
        let mut unified = [0u8; 20];
        unified[4] = 84;
        assert_eq!(parse_hidpp_unified_battery(&unified), Some(84));
        unified[4] = 0;
        unified[5] = 0x04;
        assert_eq!(parse_hidpp_unified_battery(&unified), Some(60));

        let mut status = [0u8; 7];
        status[4] = 55;
        assert_eq!(parse_hidpp_battery_status(&status), Some(55));

        let mut voltage = [0u8; 7];
        let mv = 3990u16.to_be_bytes();
        voltage[4] = mv[0];
        voltage[5] = mv[1];
        assert_eq!(parse_hidpp_voltage(&voltage), Some(80));
        assert_eq!(hidpp_voltage_percent(1500), Some(100));
        assert_eq!(hidpp_voltage_percent(1050), Some(1));
    }

    #[test]
    fn parses_qmk_raw_hid_battery() {
        // 带 Windows 前导 Report ID 0x00 的合法包
        let mut frame = [0u8; 33];
        frame[0] = 0x00;
        frame[1] = 0xA4;
        frame[2] = 76;
        let mv = 3980u16.to_le_bytes();
        frame[3] = mv[0];
        frame[4] = mv[1];
        frame[5] = 1;
        assert_eq!(
            parse_qmk_battery(&frame),
            Some(QmkReply::Battery {
                percent: 76,
                mv: 3980,
                charging: 1,
            })
        );

        // 原厂 VIA 返回 0xFF (id_unhandled)
        let mut unhandled = [0u8; 33];
        unhandled[0] = 0x00;
        unhandled[1] = 0xFF;
        assert_eq!(parse_qmk_battery(&unhandled), Some(QmkReply::Unhandled));

        // 拒绝空回显 [0x00, 0xA4, 0, 0, 0, ...]
        let mut echo = [0u8; 33];
        echo[0] = 0x00;
        echo[1] = 0xA4;
        assert_eq!(parse_qmk_battery(&echo), None);
    }
}
