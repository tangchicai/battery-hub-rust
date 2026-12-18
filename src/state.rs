use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex, OnceLock};

use crate::device::{Device, Source};
use crate::history::{self, HistoryMap, Sample};

static DEVICES: Mutex<Vec<Device>> = Mutex::new(Vec::new());
static MISSES: LazyLock<Mutex<HashMap<String, u32>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static HISTORY: OnceLock<Mutex<HistoryMap>> = OnceLock::new();

pub fn devices() -> Vec<Device> {
    DEVICES
        .lock()
        .map(|guard| guard.clone())
        .unwrap_or_default()
}

fn source_rank(source: Source) -> u8 {
    match source {
        Source::Bluetooth => 0,
        Source::Atk => 1,
        Source::Logitech => 2,
        Source::Qmk => 3,
        Source::Xbox => 4,
    }
}

fn compare_devices(a: &Device, b: &Device) -> Ordering {
    b.connected
        .cmp(&a.connected)
        .then_with(|| b.has_reading.cmp(&a.has_reading))
        .then_with(|| source_rank(a.source).cmp(&source_rank(b.source)))
        .then_with(|| a.name.cmp(&b.name))
}

pub fn set_devices(mut devices: Vec<Device>) {
    let Ok(mut guard) = DEVICES.lock() else {
        return;
    };
    let Ok(mut misses) = MISSES.lock() else {
        return;
    };

    let scanned: HashSet<String> = devices.iter().map(|device| device.id.clone()).collect();
    for old in guard.iter() {
        if scanned.contains(&old.id) {
            continue;
        }
        let miss = misses.entry(old.id.clone()).or_insert(0);
        *miss += 1;
        // 单次读取超时不要立刻把设备从界面抹掉；保留两次扫描，标记离线。
        if *miss <= 2 {
            let mut stale = old.clone();
            stale.connected = false;
            devices.push(stale);
        } else {
            misses.remove(&old.id);
        }
    }
    for id in &scanned {
        misses.remove(id);
    }

    devices.sort_by(compare_devices);
    *guard = devices;
}

pub fn record(devices: &[Device]) {
    let online: Vec<Device> = devices
        .iter()
        .filter(|device| device.connected && device.has_reading)
        .cloned()
        .collect();
    if online.is_empty() {
        return;
    }
    let state = HISTORY.get_or_init(|| Mutex::new(history::load()));
    history::append(&online);
    if let Ok(mut map) = state.lock() {
        history::merge(&mut map, &online);
    }
}

pub fn samples(device_id: &str) -> Vec<Sample> {
    let state = HISTORY.get_or_init(|| Mutex::new(history::load()));
    state
        .lock()
        .ok()
        .and_then(|map| map.get(device_id).cloned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: &str, connected: bool, has_reading: bool, source: Source) -> Device {
        Device {
            id: id.to_string(),
            name: id.to_string(),
            capacity: if has_reading { 50 } else { 0 },
            connected,
            has_reading,
            source,
        }
    }

    #[test]
    fn sorts_connected_devices_first() {
        let mut devices = vec![
            device("offline-bt", false, true, Source::Bluetooth),
            device("no-reading-atk", false, false, Source::Atk),
            device("online-atk", true, true, Source::Atk),
            device("online-bt", true, true, Source::Bluetooth),
            device("online-logi", true, true, Source::Logitech),
            device("online-qmk", true, true, Source::Qmk),
        ];
        devices.sort_by(compare_devices);
        assert_eq!(devices[0].id, "online-bt");
        assert_eq!(devices[1].id, "online-atk");
        assert_eq!(devices[2].id, "online-logi");
        assert_eq!(devices[3].id, "online-qmk");
        assert_eq!(devices[4].id, "offline-bt");
        assert_eq!(devices[5].id, "no-reading-atk");
    }
}
