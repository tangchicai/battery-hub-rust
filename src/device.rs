use crate::{bluetooth, hid, xinput};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Bluetooth,
    Atk,
    Logitech,
    Qmk,
    Xbox,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::Bluetooth => "蓝牙",
            Source::Atk => "ATK",
            Source::Logitech => "罗技",
            Source::Qmk => "QMK/VIA",
            Source::Xbox => "Xbox",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub capacity: u8,
    pub connected: bool,
    pub has_reading: bool,
    pub source: Source,
}

/// 扫描所有来源。任何一个来源失败都不影响其它来源。
pub fn scan_all() -> Vec<Device> {
    let mut devices = bluetooth::scan();
    devices.extend(hid::scan());
    devices.extend(xinput::scan());
    devices
}
