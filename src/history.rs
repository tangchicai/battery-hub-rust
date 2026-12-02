// 电量历史：追加式 TSV，30 天滚动保留。
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::device::Device;

const RETAIN_SECONDS: u64 = 30 * 24 * 60 * 60;
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub at: u64,
    pub capacity: u8,
}

pub type HistoryMap = HashMap<String, Vec<Sample>>;

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn history_path() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("BatteryHubRust").join("history.tsv")
}

fn prune(map: &mut HistoryMap, now: u64) {
    let cutoff = now.saturating_sub(RETAIN_SECONDS);
    map.retain(|_, samples| {
        samples.retain(|sample| sample.at >= cutoff && sample.capacity <= 100);
        !samples.is_empty()
    });
    for samples in map.values_mut() {
        samples.sort_by_key(|sample| sample.at);
    }
}

fn save_all(map: &HistoryMap) {
    let path = history_path();
    let Some(parent) = path.parent() else {
        return;
    };
    if fs::create_dir_all(parent).is_err() {
        return;
    }
    let temp = path.with_extension("tmp");
    let Ok(mut file) = File::create(&temp) else {
        return;
    };
    for (id, samples) in map {
        for sample in samples {
            let _ = writeln!(file, "{}\t{}\t{}", sample.at, id, sample.capacity);
        }
    }
    let _ = file.flush();
    let _ = fs::rename(temp, path);
}

pub fn load() -> HistoryMap {
    let path = history_path();
    let mut map: HistoryMap = HashMap::new();
    let Ok(file) = File::open(&path) else {
        return map;
    };
    for line in BufReader::new(file).lines().flatten() {
        let mut parts = line.split('\t');
        let (Some(at), Some(id), Some(capacity)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let (Ok(at), Ok(capacity)) = (at.parse::<u64>(), capacity.parse::<u8>()) else {
            continue;
        };
        if capacity > 100 || id.is_empty() {
            continue;
        }
        map.entry(id.to_string())
            .or_default()
            .push(Sample { at, capacity });
    }
    let before: usize = map.values().map(Vec::len).sum();
    prune(&mut map, now_secs());
    let after: usize = map.values().map(Vec::len).sum();
    if before != after {
        save_all(&map);
    }
    map
}

pub fn append(devices: &[Device]) {
    if devices.is_empty() {
        return;
    }
    let path = history_path();
    let Some(parent) = path.parent() else {
        return;
    };
    if fs::create_dir_all(parent).is_err() {
        return;
    }
    if fs::metadata(&path)
        .map(|metadata| metadata.len() > MAX_FILE_BYTES)
        .unwrap_or(false)
    {
        let map = load();
        save_all(&map);
    }
    let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) else {
        return;
    };
    let now = now_secs();
    for device in devices {
        let _ = writeln!(file, "{}\t{}\t{}", now, device.id, device.capacity);
    }
    let _ = file.flush();
}

pub fn merge(map: &mut HistoryMap, devices: &[Device]) {
    let now = now_secs();
    for device in devices {
        let samples = map.entry(device.id.clone()).or_default();
        if let Some(last) = samples.last_mut() {
            if last.at == now {
                last.capacity = device.capacity;
                continue;
            }
        }
        samples.push(Sample {
            at: now,
            capacity: device.capacity,
        });
    }
    prune(map, now);
}

#[cfg(test)]
mod tests {
    use super::prune;
    use crate::device::{Device, Source};
    use std::collections::HashMap;

    #[test]
    fn prunes_old_samples() {
        let now = 4_000_000u64;
        let mut map = HashMap::new();
        map.insert(
            "a".to_string(),
            vec![
                super::Sample { at: now - 40 * 24 * 3600, capacity: 50 },
                super::Sample { at: now - 100, capacity: 60 },
                super::Sample { at: now - 200, capacity: 70 },
            ],
        );
        prune(&mut map, now);
        assert_eq!(map["a"].len(), 2);
        assert_eq!(map["a"][0].capacity, 70);
        assert_eq!(map["a"][1].capacity, 60);
    }

    #[test]
    fn appends_and_loads_current_sample() {
        let base = std::env::temp_dir().join(format!("battery-history-test-{}", std::process::id()));
        let old_localappdata = std::env::var_os("LOCALAPPDATA");
        let _ = std::fs::remove_dir_all(&base);
        std::env::set_var("LOCALAPPDATA", &base);

        super::append(&[Device {
            id: "test:device".to_string(),
            name: "Test Device".to_string(),
            capacity: 64,
            connected: true,
            has_reading: true,
            source: Source::Bluetooth,
        }]);
        let map = super::load();
        assert_eq!(map["test:device"].len(), 1);
        assert_eq!(map["test:device"][0].capacity, 64);

        if let Some(old) = old_localappdata {
            std::env::set_var("LOCALAPPDATA", old);
        } else {
            std::env::remove_var("LOCALAPPDATA");
        }
        let _ = std::fs::remove_dir_all(&base);
    }
}
