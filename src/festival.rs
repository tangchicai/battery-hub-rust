// 轻量节假日微彩蛋：零动画、零定时器、零第三方依赖。
// 支持环境变量 BATTERY_HUB_FESTIVAL=christmas|newyear|cny|midautumn|halloween|off 预览或关闭。
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Festival {
    Christmas,
    NewYear,
    SpringFestival,
    MidAutumn,
    Halloween,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Override {
    Auto,
    Disabled,
    Force(Festival),
}

#[repr(C)]
#[derive(Default)]
struct SYSTEMTIME {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetLocalTime(system_time: *mut SYSTEMTIME);
}

const fn rgb(red: u32, green: u32, blue: u32) -> u32 {
    red | (green << 8) | (blue << 16)
}

// 2026–2035 农历春节（正月初一）与中秋（八月十五）公历日期。
const LUNAR_TABLE: &[(u16, (u16, u16), (u16, u16))] = &[
    (2026, (2, 17), (9, 25)),
    (2027, (2, 6), (9, 15)),
    (2028, (1, 26), (10, 3)),
    (2029, (2, 13), (9, 22)),
    (2030, (2, 3), (9, 12)),
    (2031, (1, 23), (10, 1)),
    (2032, (2, 11), (9, 19)),
    (2033, (1, 31), (9, 8)),
    (2034, (2, 19), (9, 27)),
    (2035, (2, 8), (9, 16)),
];

fn parse_override(value: &str) -> Override {
    match value.trim().to_ascii_lowercase().as_str() {
        "off" | "0" | "none" => Override::Disabled,
        "christmas" | "xmas" => Override::Force(Festival::Christmas),
        "newyear" => Override::Force(Festival::NewYear),
        "cny" | "spring" => Override::Force(Festival::SpringFestival),
        "midautumn" | "mid" => Override::Force(Festival::MidAutumn),
        "halloween" => Override::Force(Festival::Halloween),
        _ => Override::Auto,
    }
}

pub fn current() -> Option<Festival> {
    static OVERRIDE: OnceLock<Override> = OnceLock::new();
    match *OVERRIDE.get_or_init(|| {
        std::env::var("BATTERY_HUB_FESTIVAL")
            .map(|v| parse_override(&v))
            .unwrap_or(Override::Auto)
    }) {
        Override::Disabled => None,
        Override::Force(festival) => Some(festival),
        Override::Auto => detect_today(),
    }
}

fn detect_today() -> Option<Festival> {
    let mut st = SYSTEMTIME::default();
    unsafe { GetLocalTime(&mut st) };
    detect_date(st.year, st.month, st.day)
}

pub fn detect_date(year: u16, month: u16, day: u16) -> Option<Festival> {
    if month == 12 && (day == 24 || day == 25) {
        return Some(Festival::Christmas);
    }
    if (month == 12 && day == 31) || (month == 1 && day == 1) {
        return Some(Festival::NewYear);
    }
    if month == 10 && day == 31 {
        return Some(Festival::Halloween);
    }
    if let Some(&(_, (cm, cd), (mm, md))) = LUNAR_TABLE.iter().find(|&&(y, _, _)| y == year) {
        // 2026–2035 春节均在 1/23–2/19，用 1~2 月日序直接覆盖除夕(-1)到初三(+3)。
        if month == 1 || month == 2 {
            let doy = |m: u16, d: u16| if m == 1 { d as i32 } else { 31 + d as i32 };
            let diff = doy(month, day) - doy(cm, cd);
            if (-1..=3).contains(&diff) {
                return Some(Festival::SpringFestival);
            }
        }
        if month == mm && day == md {
            return Some(Festival::MidAutumn);
        }
    }
    None
}

impl Festival {
    pub fn greeting(self) -> &'static str {
        match self {
            Festival::Christmas => "圣诞快乐",
            Festival::NewYear => "新年快乐",
            Festival::SpringFestival => "春节快乐",
            Festival::MidAutumn => "中秋快乐",
            Festival::Halloween => "万圣节快乐",
        }
    }

    /// 面板「近 7 天 / 近 30 天」高亮强调色（Win32 COLORREF: 0x00BBGGRR）。
    pub fn accent(self, dark: bool) -> u32 {
        match (self, dark) {
            (Festival::Christmas, false) => rgb(201, 60, 50),
            (Festival::Christmas, true) => rgb(224, 92, 82),
            (Festival::NewYear, false) => rgb(212, 166, 38),
            (Festival::NewYear, true) => rgb(234, 194, 74),
            (Festival::SpringFestival, false) => rgb(214, 54, 47),
            (Festival::SpringFestival, true) => rgb(232, 90, 82),
            (Festival::MidAutumn, false) => rgb(204, 154, 32),
            (Festival::MidAutumn, true) => rgb(232, 191, 78),
            (Festival::Halloween, false) => rgb(230, 114, 38),
            (Festival::Halloween, true) => rgb(242, 140, 72),
        }
    }

    /// 托盘图标正常电量（>30%）填充色（32-bit BGRA: 0xAA_RR_GG_BB）。
    /// 刻意避开低电量红/橙，保留警告辨识度。
    pub fn tray_fill(self, dark_taskbar: bool) -> u32 {
        match (self, dark_taskbar) {
            (Festival::Christmas, false) => 0xFF_2E_8B_57,
            (Festival::Christmas, true) => 0xFF_4A_D2_84,
            (Festival::NewYear, false) => 0xFF_D4_A6_26,
            (Festival::NewYear, true) => 0xFF_F2_C9_4C,
            (Festival::SpringFestival, false) => 0xFF_D9_A5_20,
            (Festival::SpringFestival, true) => 0xFF_F5_C5_42,
            (Festival::MidAutumn, false) => 0xFF_CC_9A_20,
            (Festival::MidAutumn, true) => 0xFF_E8_BF_4E,
            (Festival::Halloween, false) => 0xFF_8E_44_AD,
            (Festival::Halloween, true) => 0xFF_B0_7C_FF,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{detect_date, parse_override, Festival, Override};

    #[test]
    fn detects_solar_festivals() {
        assert_eq!(detect_date(2026, 12, 24), Some(Festival::Christmas));
        assert_eq!(detect_date(2026, 12, 25), Some(Festival::Christmas));
        assert_eq!(detect_date(2026, 12, 31), Some(Festival::NewYear));
        assert_eq!(detect_date(2027, 1, 1), Some(Festival::NewYear));
        assert_eq!(detect_date(2026, 10, 31), Some(Festival::Halloween));
        assert_eq!(detect_date(2026, 6, 10), None);
    }

    #[test]
    fn detects_lunar_festivals() {
        assert_eq!(detect_date(2026, 2, 16), Some(Festival::SpringFestival));
        assert_eq!(detect_date(2026, 2, 17), Some(Festival::SpringFestival));
        assert_eq!(detect_date(2026, 2, 20), Some(Festival::SpringFestival));
        assert_eq!(detect_date(2026, 2, 21), None);
        assert_eq!(detect_date(2026, 9, 25), Some(Festival::MidAutumn));

        assert_eq!(detect_date(2028, 1, 25), Some(Festival::SpringFestival));
        assert_eq!(detect_date(2028, 1, 29), Some(Festival::SpringFestival));
        assert_eq!(detect_date(2028, 10, 3), Some(Festival::MidAutumn));

        assert_eq!(detect_date(2033, 1, 31), Some(Festival::SpringFestival));
        assert_eq!(detect_date(2033, 2, 3), Some(Festival::SpringFestival));
        assert_eq!(detect_date(2033, 9, 8), Some(Festival::MidAutumn));
    }

    #[test]
    fn parses_env_overrides() {
        assert_eq!(parse_override("off"), Override::Disabled);
        assert_eq!(parse_override("0"), Override::Disabled);
        assert_eq!(parse_override("none"), Override::Disabled);
        assert_eq!(parse_override("christmas"), Override::Force(Festival::Christmas));
        assert_eq!(parse_override(" XMAS "), Override::Force(Festival::Christmas));
        assert_eq!(parse_override("newyear"), Override::Force(Festival::NewYear));
        assert_eq!(parse_override("cny"), Override::Force(Festival::SpringFestival));
        assert_eq!(parse_override("spring"), Override::Force(Festival::SpringFestival));
        assert_eq!(parse_override("midautumn"), Override::Force(Festival::MidAutumn));
        assert_eq!(parse_override("mid"), Override::Force(Festival::MidAutumn));
        assert_eq!(parse_override("halloween"), Override::Force(Festival::Halloween));
        assert_eq!(parse_override("unknown"), Override::Auto);
    }
}
