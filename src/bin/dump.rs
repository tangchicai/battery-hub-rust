use battery_hub_rust::{device, hid, wgi, xinput};

fn main() {
    let devices = device::scan_all();
    for device in &devices {
        let capacity = if device.has_reading {
            format!("{}%", device.capacity)
        } else {
            "--".to_string()
        };
        let status = if !device.has_reading {
            "no-reading"
        } else if device.connected {
            "connected"
        } else {
            "offline"
        };
        println!(
            "[{}]\t{}\t{}\t{}\t{}",
            device.source.label(),
            device.name,
            capacity,
            status,
            device.id
        );
    }
    if devices.is_empty() {
        println!("no battery devices");
    }

    println!("--- logitech hid++ ---");
    for line in hid::logitech_diagnose() {
        println!("{line}");
    }

    println!("--- qmk/via raw hid ---");
    for line in hid::qmk_diagnose() {
        println!("{line}");
    }

    println!("--- xinput ---");
    for line in xinput::diagnose() {
        println!("{line}");
    }

    println!("--- wgi ---");
    match wgi::battery() {
        Some(level) => println!("Windows.Gaming.Input battery={level}%"),
        None => println!("Windows.Gaming.Input battery=none"),
    }

    if let Some((path, report)) = hid::xbox_hid_report() {
        println!("--- xbox hid ---");
        println!("path={path}");
        let bytes: Vec<String> = report.iter().map(|byte| format!("{byte:02X}")).collect();
        println!(
            "len={} last={:?} bytes={}",
            report.len(),
            report.last(),
            bytes.join(" ")
        );
    }

    let microsoft: Vec<String> = hid::debug_interfaces()
        .into_iter()
        .filter(|line| line.starts_with("045E:"))
        .collect();
    if !microsoft.is_empty() {
        println!("--- Microsoft HID ---");
        for line in microsoft {
            println!("{line}");
        }
    }
}
