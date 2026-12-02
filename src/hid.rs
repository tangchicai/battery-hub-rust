// ATK 鼠标电量：直接走 Windows HID（hid.dll + cfgmgr32.dll），不依赖 node-hid。
// 协议移植自 battery-hub-lite 的 ATK 驱动：BitMouse / Holtek / Compx / 表驱动型号。
use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::null_mut;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::device::{Device, Source};

type HANDLE = *mut c_void;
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
const ATK_VENDOR_ID: u16 = 0x373b;

const HID_INTERFACE_GUID: GUID = GUID {
    data1: 0x4d1e_55b2,
    data2: 0xf16f,
    data3: 0x11cf,
    data4: [0x88, 0xcb, 0x00, 0x11, 0x11, 0x00, 0x00, 0x30],
};

#[repr(C)]
#[derive(Clone, Copy)]
struct GUID {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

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
    fn LoadLibraryW(name: *const u16) -> HANDLE;
    fn GetProcAddress(module: HANDLE, name: *const u8) -> *mut c_void;
    fn CreateFileW(
        name: *const u16,
        access: u32,
        share: u32,
        security: *const c_void,
        creation: u32,
        flags: u32,
        template: HANDLE,
    ) -> HANDLE;
    fn ReadFile(handle: HANDLE, buffer: *mut c_void, length: u32, read: *mut u32, overlapped: *mut Overlapped) -> BOOL;
    fn WriteFile(handle: HANDLE, buffer: *const c_void, length: u32, written: *mut u32, overlapped: *mut Overlapped) -> BOOL;
    fn GetOverlappedResult(handle: HANDLE, overlapped: *mut Overlapped, transferred: *mut u32, wait: BOOL) -> BOOL;
    fn CancelIoEx(handle: HANDLE, overlapped: *mut Overlapped) -> BOOL;
    fn CreateEventW(security: *const c_void, manual_reset: BOOL, initial_state: BOOL, name: *const u16) -> HANDLE;
    fn ResetEvent(event: HANDLE) -> BOOL;
    fn WaitForSingleObject(handle: HANDLE, milliseconds: u32) -> u32;
    fn CloseHandle(handle: HANDLE) -> BOOL;
    fn GetLastError() -> u32;
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn proc(module: HANDLE, name: &[u8]) -> *mut c_void {
    unsafe { GetProcAddress(module, name.as_ptr()) }
}

fn api() -> Option<&'static WinApi> {
    static API: OnceLock<Option<WinApi>> = OnceLock::new();
    API.get_or_init(|| unsafe {
        let cfg = LoadLibraryW(wide("cfgmgr32.dll").as_ptr());
        let hid = LoadLibraryW(wide("hid.dll").as_ptr());
        if cfg.is_null() || hid.is_null() {
            return None;
        }
        let interface_list_size = proc(cfg, b"CM_Get_Device_Interface_List_SizeW\0");
        let interface_list = proc(cfg, b"CM_Get_Device_Interface_ListW\0");
        let get_attributes = proc(hid, b"HidD_GetAttributes\0");
        let get_preparsed_data = proc(hid, b"HidD_GetPreparsedData\0");
        let free_preparsed_data = proc(hid, b"HidD_FreePreparsedData\0");
        let get_caps = proc(hid, b"HidP_GetCaps\0");
        let get_product_string = proc(hid, b"HidD_GetProductString\0");
        let get_serial_number_string = proc(hid, b"HidD_GetSerialNumberString\0");
        let set_feature = proc(hid, b"HidD_SetFeature\0");
        let get_feature = proc(hid, b"HidD_GetFeature\0");
        let get_input_report = proc(hid, b"HidD_GetInputReport\0");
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
            get_input_report: if get_input_report.is_null() {
                None
            } else {
                Some(std::mem::transmute(get_input_report))
            },
        })
    })
    .as_ref()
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

struct HidInfo {
    vendor_id: u16,
    product_id: u16,
    serial: String,
    product: String,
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
            if self.handle != INVALID_HANDLE_VALUE as HANDLE {
                CloseHandle(self.handle);
            }
        }
    }
}

fn get_string(
    handle: HANDLE,
    function: HidGetString,
    buffer_units: usize,
) -> String {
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
        let handle = unsafe {
            CreateFileW(
                path_wide.as_ptr(),
                access,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null_mut(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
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

        let event = unsafe { CreateEventW(null_mut(), 0, 0, null_mut()) };
        if event.is_null() {
            unsafe { CloseHandle(handle) };
            return None;
        }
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

    fn info(&self) -> Option<HidInfo> {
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
        let product = get_string(self.handle, api.get_product_string, 256);
        let serial = get_string(self.handle, api.get_serial_number_string, 256);
        Some(HidInfo {
            vendor_id: attributes.vendor_id,
            product_id: attributes.product_id,
            serial,
            product,
            usage_page: self.usage_page,
            usage: self.usage,
        })
    }

    fn read(&self, timeout_ms: u32) -> Option<Vec<u8>> {
        if self.input_len == 0 {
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
                    // 取消是异步的：必须等 IRP 真正结束（bWait=TRUE）才能返回，
                    // 否则栈上的 overlapped 和读缓冲被释放后，内核可能继续
                    // 往已释放内存写数据。取消后的等待通常会立即完成。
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
        // 有的设备报告 ID 为 1，有的无编号；两种都试一次。
        for report_id in [0u8, 1u8] {
            buffer[0] = report_id;
            if unsafe { get_report(self.handle, buffer.as_mut_ptr(), buffer.len() as u32) } != 0 {
                return Some(buffer);
            }
        }
        None
    }

    fn write(&self, data: &[u8], timeout_ms: u32) -> bool {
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
                    // 同 read()：等取消真正完成再返回，避免内核继续写入
                    // 已释放的栈上 overlapped / 写缓冲。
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

#[derive(Clone, Debug)]
struct AtkDevice {
    key: String,
    name: String,
    product_id: u16,
    channels: Vec<Channel>,
}

fn inspect_path(path: &str) -> Option<(HidInfo, Channel)> {
    let handle = HidHandle::open_query(path)?;
    let info = handle.info()?;
    let channel = Channel {
        path: path.to_string(),
        usage_page: info.usage_page,
        usage: info.usage,
    };
    Some((info, channel))
}

// HIDP_CAPS 里的 UsagePage/Usage 在结构体首部；但为了兼容不同版本，直接从
// HidP_GetCaps 的结果读取并在 open 时保留。这里用第二个句柄重新取一次。
fn list_atk_devices() -> Vec<AtkDevice> {
    let mut map: HashMap<String, AtkDevice> = HashMap::new();
    for path in interface_paths() {
        let Some((info, channel)) = inspect_path(&path) else {
            continue;
        };
        if info.vendor_id != ATK_VENDOR_ID {
            continue;
        }
        let key = format!("{:04x}:{:04x}:{}", info.vendor_id, info.product_id, info.serial);
        let entry = map.entry(key.clone()).or_insert_with(|| AtkDevice {
            key,
            name: if info.product.is_empty() {
                format!("ATK 鼠标 ({:04X}:{:04X})", info.vendor_id, info.product_id)
            } else {
                info.product.clone()
            },
            product_id: info.product_id,
            channels: Vec::new(),
        });
        if !entry.channels.iter().any(|existing| existing.path == channel.path) {
            entry.channels.push(channel);
        }
    }
    let mut devices: Vec<_> = map.into_values().collect();
    devices.sort_by(|a, b| a.name.cmp(&b.name).then(a.key.cmp(&b.key)));
    devices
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

fn pad64(prefix: &[u8]) -> Vec<u8> {
    let mut value = vec![0u8; 64];
    let copy = prefix.len().min(64);
    value[..copy].copy_from_slice(&prefix[..copy]);
    value
}

fn bitmouse_request(command: u8) -> Vec<u8> {
    let mut value = vec![0u8; 64];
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
    if level < 1 || level > 100 {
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
    if level < 1 || level > 100 {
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
                StepResult::Offline => return None,
                StepResult::Reading(_) => return None,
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

pub fn scan() -> Vec<Device> {
    let mut devices = Vec::new();
    for device in list_atk_devices() {
        let id = format!("atk:{}", device.key);
        let name = device.name.clone();
        match read_atk(&device) {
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
    devices
}

/// Xbox 手柄的 HID 输入报告。Xbox One / Series 的原生 17 字节报告最后
/// 一个字节是电池强度；XInput 在部分无线/蓝牙连接上会返回
/// BATTERY_TYPE_DISCONNECTED，所以这里作为回退路径。
pub fn xbox_hid_report() -> Option<(String, Vec<u8>)> {
    for path in interface_paths() {
        let Some((info, _channel)) = inspect_path(&path) else {
            continue;
        };
        if info.vendor_id != 0x045e || info.usage_page != 0x0001 || info.usage != 0x0005 {
            continue;
        }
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
    // 原生 GIP 载荷是 16 字节，Windows HID 读取时可能多一个 report ID，共 17 字节；
    // 两种情况下最后一个字节都是 Battery Strength。
    if report.len() < 16 {
        return None;
    }
    // Xbox 的 Battery Strength 字段是档位标志：低两位 0/1/2/3
    // 对应 10% / 40% / 70% / 100%，不是连续百分比。
    let flags = *report.last()?;
    Some(match flags & 0x03 {
        0 => 10,
        1 => 40,
        2 => 70,
        _ => 100,
    })
}

/// 诊断用：列出当前系统所有可打开的 HID 接口及其 usage。
pub fn debug_interfaces() -> Vec<String> {
    let mut lines = Vec::new();
    for path in interface_paths() {
        if let Some((info, channel)) = inspect_path(&path) {
            lines.push(format!(
                "{:04X}:{:04X}\tpage={:04X}\tusage={:04X}\t{}\t{}",
                info.vendor_id,
                info.product_id,
                channel.usage_page,
                channel.usage,
                if info.product.is_empty() { "(无名称)" } else { &info.product },
                path
            ));
        }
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
}
