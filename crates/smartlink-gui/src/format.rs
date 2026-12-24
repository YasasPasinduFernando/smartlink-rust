//! Display formatting helpers (headless-safe).

use smartlink_core::{ConnectionCategory, DeviceType, ThemePreference};

pub fn format_mbps(v: Option<f64>) -> String {
    match v {
        Some(x) if x.is_finite() => format!("{x:.1} Mbps"),
        _ => "—".into(),
    }
}

pub fn format_ms(v: Option<f64>) -> String {
    match v {
        Some(x) if x.is_finite() => format!("{x:.0} ms"),
        _ => "—".into(),
    }
}

pub fn bytes_human(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = bytes as f64;
    let mut i = 0usize;
    while v >= 1024.0 && i + 1 < UNITS.len() {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{bytes} {}", UNITS[i])
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}

pub fn signal_bars(pct: Option<u8>) -> String {
    match pct {
        Some(p) if p >= 80 => "▂▄▆█".into(),
        Some(p) if p >= 55 => "▂▄▆░".into(),
        Some(p) if p >= 30 => "▂▄░░".into(),
        Some(p) if p > 0 => "▂░░░".into(),
        Some(_) | None => "————".into(),
    }
}

pub fn category_label(c: ConnectionCategory) -> &'static str {
    match c {
        ConnectionCategory::Unlimited => "Unlimited",
        ConnectionCategory::Limited => "Limited",
        ConnectionCategory::Preferred => "Preferred",
        ConnectionCategory::Backup => "Backup",
        ConnectionCategory::Disabled => "Disabled",
    }
}

pub fn device_label(d: DeviceType) -> &'static str {
    match d {
        DeviceType::Wifi => "Wi-Fi",
        DeviceType::Ethernet => "Ethernet",
        DeviceType::UsbTether => "USB tether",
        DeviceType::UsbWifi => "USB Wi-Fi",
        DeviceType::Modem => "Modem / 5G",
        DeviceType::Bridge => "Bridge",
        DeviceType::Loopback => "Loopback",
        DeviceType::Unknown => "Unknown",
    }
}

pub fn theme_label(t: ThemePreference) -> &'static str {
    match t {
        ThemePreference::Light => "Light",
        ThemePreference::Dark => "Dark",
        ThemePreference::System => "System",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_and_rates() {
        assert_eq!(bytes_human(512), "512 B");
        assert_eq!(bytes_human(2048), "2.0 KiB");
        assert_eq!(format_mbps(Some(12.34)), "12.3 Mbps");
        assert_eq!(format_ms(None), "—");
    }
}
