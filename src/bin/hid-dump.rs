use battery_hub_rust::hid;

fn main() {
    let lines = hid::debug_interfaces();
    if lines.is_empty() {
        println!("no readable HID interfaces");
        return;
    }
    for line in lines {
        println!("{line}");
    }
}
