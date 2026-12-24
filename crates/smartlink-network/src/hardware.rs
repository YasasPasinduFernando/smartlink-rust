//! Hardware discovery from sysfs — never claims MULTI_WIFI without 2+ wifi ifaces.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use smartlink_core::{AdapterInfo, DeviceType};

/// Hardware capability flags. MULTI_WIFI is only set when ≥2 Wi-Fi interfaces exist.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InterfaceCapability {
    SingleWifi,
    MultiWifi,
    Ethernet,
    UsbTether,
    Modem,
}

/// Inspect sysfs to classify adapters and capabilities.
#[derive(Debug, Clone)]
pub struct HardwareDetector {
    sys_net: PathBuf,
}

impl Default for HardwareDetector {
    fn default() -> Self {
        Self {
            sys_net: PathBuf::from("/sys/class/net"),
        }
    }
}

impl HardwareDetector {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_sys_net(sys_net: impl Into<PathBuf>) -> Self {
        Self {
            sys_net: sys_net.into(),
        }
    }

    pub fn list_adapters(&self) -> Vec<AdapterInfo> {
        let mut adapters = Vec::new();
        let Ok(entries) = fs::read_dir(&self.sys_net) else {
            return adapters;
        };
        let mut names: Vec<_> = entries.filter_map(|e| e.ok()).map(|e| e.path()).collect();
        names.sort();
        for entry in names {
            let Some(name) = entry.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name == "lo" {
                adapters.push(AdapterInfo {
                    name: name.into(),
                    device_type: DeviceType::Loopback,
                    mac_address: read_text(&entry.join("address")),
                    driver: None,
                    is_up: is_up(&entry),
                    supports_wifi: false,
                    is_usb: false,
                    vendor: None,
                    product: None,
                });
                continue;
            }
            adapters.push(classify(&entry));
        }
        adapters
    }

    pub fn capabilities(&self, adapters: Option<&[AdapterInfo]>) -> HashSet<InterfaceCapability> {
        let owned;
        let adapters = match adapters {
            Some(a) => a,
            None => {
                owned = self.list_adapters();
                owned.as_slice()
            }
        };
        let mut caps = HashSet::new();
        let wifi_count = adapters
            .iter()
            .filter(|a| {
                a.supports_wifi || matches!(a.device_type, DeviceType::Wifi | DeviceType::UsbWifi)
            })
            .count();
        // Never claim MULTI_WIFI unless 2+ wifi interfaces are present.
        if wifi_count >= 2 {
            caps.insert(InterfaceCapability::MultiWifi);
        } else if wifi_count == 1 {
            caps.insert(InterfaceCapability::SingleWifi);
        }
        if adapters
            .iter()
            .any(|a| a.device_type == DeviceType::Ethernet)
        {
            caps.insert(InterfaceCapability::Ethernet);
        }
        if adapters
            .iter()
            .any(|a| a.device_type == DeviceType::UsbTether)
        {
            caps.insert(InterfaceCapability::UsbTether);
        }
        if adapters.iter().any(|a| a.device_type == DeviceType::Modem) {
            caps.insert(InterfaceCapability::Modem);
        }
        caps
    }

    pub fn supports_simultaneous_wifi(&self, adapters: Option<&[AdapterInfo]>) -> bool {
        self.capabilities(adapters)
            .contains(&InterfaceCapability::MultiWifi)
    }

    pub fn wifi_count(&self, adapters: Option<&[AdapterInfo]>) -> usize {
        let owned;
        let adapters = match adapters {
            Some(a) => a,
            None => {
                owned = self.list_adapters();
                owned.as_slice()
            }
        };
        adapters
            .iter()
            .filter(|a| {
                a.supports_wifi || matches!(a.device_type, DeviceType::Wifi | DeviceType::UsbWifi)
            })
            .count()
    }
}

fn classify(entry: &Path) -> AdapterInfo {
    let name = entry.file_name().and_then(|n| n.to_str()).unwrap_or("?");
    let mut device_type = DeviceType::Unknown;
    let mut supports_wifi = false;
    let mut is_usb = false;
    let mut driver = read_driver(entry);
    let mac = read_text(&entry.join("address"));
    let up = is_up(entry);
    let mut vendor = None;
    let mut product = None;

    if entry.join("wireless").exists() || entry.join("phy80211").exists() {
        supports_wifi = true;
        device_type = DeviceType::Wifi;
    }
    if entry.join("bridge").exists() {
        device_type = DeviceType::Bridge;
    }

    let device_link = entry.join("device");
    if device_link.exists() {
        let uevent = parse_uevent(&device_link.join("uevent"));
        if driver.is_none() {
            driver = uevent.get("DRIVER").cloned();
        }
        let resolved = fs::canonicalize(&device_link).ok();
        if resolved
            .as_ref()
            .map(|p| p.to_string_lossy().to_ascii_lowercase().contains("usb"))
            .unwrap_or(false)
            || uevent.get("DEVTYPE").map(String::as_str) == Some("usb_interface")
        {
            is_usb = true;
        }
        vendor = uevent
            .get("ID_VENDOR_FROM_DATABASE")
            .or(uevent.get("PRODUCT"))
            .cloned();
        product = uevent.get("ID_MODEL_FROM_DATABASE").cloned();
    }

    if is_usb && !supports_wifi {
        let usb_tether = matches!(
            driver.as_deref(),
            Some("rndis_host" | "cdc_ether" | "ipheth" | "cdc_ncm")
        ) || name.starts_with("usb")
            || name.starts_with("enx");
        if usb_tether {
            device_type = DeviceType::UsbTether;
        }
    } else if is_usb && supports_wifi {
        device_type = DeviceType::UsbWifi;
    }

    if device_type == DeviceType::Unknown
        && device_link.exists()
        && !supports_wifi
        && (name.starts_with("en") || name.starts_with("eth"))
    {
        device_type = DeviceType::Ethernet;
    }

    if name.starts_with("wwan") || matches!(driver.as_deref(), Some("qmi_wwan" | "cdc_mbim")) {
        device_type = DeviceType::Modem;
    }

    AdapterInfo {
        name: name.into(),
        device_type,
        mac_address: mac,
        driver,
        is_up: up,
        supports_wifi,
        is_usb,
        vendor,
        product,
    }
}

fn is_up(entry: &Path) -> bool {
    matches!(
        read_text(&entry.join("operstate")).as_deref(),
        Some("up" | "unknown")
    )
}

fn read_driver(entry: &Path) -> Option<String> {
    let driver_link = entry.join("device/driver");
    fs::canonicalize(driver_link)
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
}

fn read_text(path: &Path) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn parse_uevent(path: &Path) -> std::collections::HashMap<String, String> {
    let mut result = std::collections::HashMap::new();
    let Ok(text) = fs::read_to_string(path) else {
        return result;
    };
    for line in text.lines() {
        if let Some((k, v)) = line.split_once('=') {
            result.insert(k.to_string(), v.to_string());
        }
    }
    result
}

/// Parse `ip -br link show` output for tests / fallbacks.
pub fn parse_ip_link_brief(output: &str) -> Vec<(String, String)> {
    output
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let name = parts.next()?.to_string();
            let state = parts.next()?.to_string();
            Some((name, state))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(path: &Path, text: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, text).unwrap();
    }

    #[test]
    fn detect_single_wifi_not_multi() {
        let dir = tempfile::tempdir().unwrap();
        let net = dir.path();
        let wlan = net.join("wlan0");
        touch(&wlan.join("operstate"), "up");
        touch(&wlan.join("address"), "aa:bb:cc:dd:ee:ff");
        fs::create_dir_all(wlan.join("wireless")).unwrap();
        touch(&wlan.join("device/uevent"), "DRIVER=iwlwifi\n");

        let det = HardwareDetector::with_sys_net(net);
        let adapters = det.list_adapters();
        assert_eq!(adapters.len(), 1);
        assert_eq!(adapters[0].device_type, DeviceType::Wifi);
        assert!(adapters[0].supports_wifi);
        let caps = det.capabilities(Some(&adapters));
        assert!(caps.contains(&InterfaceCapability::SingleWifi));
        assert!(!caps.contains(&InterfaceCapability::MultiWifi));
        assert!(!det.supports_simultaneous_wifi(Some(&adapters)));
    }

    #[test]
    fn detect_multi_wifi_and_ethernet_usb() {
        let dir = tempfile::tempdir().unwrap();
        let net = dir.path();
        for name in ["wlan0", "wlan1"] {
            let w = net.join(name);
            touch(&w.join("operstate"), "up");
            fs::create_dir_all(w.join("wireless")).unwrap();
        }
        let eth = net.join("eth0");
        touch(&eth.join("operstate"), "up");
        touch(&eth.join("device/uevent"), "DRIVER=e1000e\n");
        // create device dir so ethernet heuristic matches
        fs::create_dir_all(eth.join("device")).unwrap();

        let usb = net.join("usb0");
        touch(&usb.join("operstate"), "up");
        touch(
            &usb.join("device/uevent"),
            "DRIVER=rndis_host\nDEVTYPE=usb_interface\n",
        );
        // Fake USB path by creating a symlink tree is hard; set driver via uevent + name.
        // classify uses name.startswith("usb") for tether when is_usb — force via canonicalize.
        // For unit test, name `usb0` + driver rndis is enough if is_usb true.
        // Make device resolve under a path containing "usb":
        let fake_usb = dir.path().join("sys/devices/usb/device");
        fs::create_dir_all(&fake_usb).unwrap();
        let _ = fs::remove_dir_all(usb.join("device"));
        std::os::unix::fs::symlink(&fake_usb, usb.join("device")).unwrap();
        touch(
            &fake_usb.join("uevent"),
            "DRIVER=rndis_host\nDEVTYPE=usb_interface\n",
        );

        let det = HardwareDetector::with_sys_net(net);
        let adapters = det.list_adapters();
        assert!(det.supports_simultaneous_wifi(Some(&adapters)));
        assert_eq!(det.wifi_count(Some(&adapters)), 2);
        let caps = det.capabilities(Some(&adapters));
        assert!(caps.contains(&InterfaceCapability::MultiWifi));
        assert!(caps.contains(&InterfaceCapability::Ethernet));
        assert!(caps.contains(&InterfaceCapability::UsbTether));
    }

    #[test]
    fn parse_ip_link() {
        let out = "wlan0            UP             aa:bb\nusb0             DOWN           cc:dd\n";
        let rows = parse_ip_link_brief(out);
        assert_eq!(rows[0].0, "wlan0");
        assert_eq!(rows[0].1, "UP");
    }
}
