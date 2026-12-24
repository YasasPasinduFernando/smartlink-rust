//! NetworkManager backend via zbus (`org.freedesktop.NetworkManager`).
//!
//! Discovery (list devices / connections / active) is always read-only and safe.
//! Activate / deactivate only run when `live_mode` is explicitly enabled.

use std::collections::HashMap;

use smartlink_core::{AdapterInfo, ConnectionCategory, ConnectionProfile, DeviceType};
use tracing::{debug, info, warn};
use uuid::Uuid;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue};

use crate::error::{NetworkError, Result};
use crate::hardware::HardwareDetector;
use crate::service::NetworkService;

const NM_DEST: &str = "org.freedesktop.NetworkManager";
const NM_PATH: &str = "/org/freedesktop/NetworkManager";
const SETTINGS_PATH: &str = "/org/freedesktop/NetworkManager/Settings";

/// Live NetworkManager backend. Mutations require `live_mode = true`.
pub struct NmBackend {
    live_mode: bool,
    detector: HardwareDetector,
    category_overrides: HashMap<Uuid, ConnectionCategory>,
    priority_overrides: HashMap<Uuid, i32>,
}

impl Default for NmBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl NmBackend {
    /// Read-only discovery backend (safe default).
    pub fn new() -> Self {
        Self {
            live_mode: false,
            detector: HardwareDetector::new(),
            category_overrides: HashMap::new(),
            priority_overrides: HashMap::new(),
        }
    }

    pub fn with_live_mode(mut self, enabled: bool) -> Self {
        self.live_mode = enabled;
        self
    }

    pub fn set_live_mode(&mut self, enabled: bool) {
        self.live_mode = enabled;
    }

    pub fn live_mode(&self) -> bool {
        self.live_mode
    }

    pub fn set_category(&mut self, id: Uuid, category: ConnectionCategory) {
        self.category_overrides.insert(id, category);
    }

    pub fn set_priority(&mut self, id: Uuid, priority: i32) {
        self.priority_overrides.insert(id, priority);
    }

    fn system_bus() -> Result<Connection> {
        Connection::system().map_err(|e| NetworkError::Dbus(e.to_string()))
    }

    fn nm_proxy(conn: &Connection) -> Result<Proxy<'static>> {
        Proxy::new(conn, NM_DEST, NM_PATH, "org.freedesktop.NetworkManager")
            .map_err(|e| NetworkError::Dbus(e.to_string()))
    }

    fn settings_proxy(conn: &Connection) -> Result<Proxy<'static>> {
        Proxy::new(
            conn,
            NM_DEST,
            SETTINGS_PATH,
            "org.freedesktop.NetworkManager.Settings",
        )
        .map_err(|e| NetworkError::Dbus(e.to_string()))
    }

    /// List NetworkManager devices (read-only).
    pub fn list_nm_devices(&self) -> Result<Vec<NmDeviceInfo>> {
        let conn = Self::system_bus()?;
        let nm = Self::nm_proxy(&conn)?;
        let paths: Vec<OwnedObjectPath> = nm
            .get_property("Devices")
            .map_err(|e| NetworkError::Dbus(e.to_string()))?;
        let mut out = Vec::new();
        for path in paths {
            let dev = Proxy::new(
                &conn,
                NM_DEST,
                path.as_str(),
                "org.freedesktop.NetworkManager.Device",
            )
            .map_err(|e| NetworkError::Dbus(e.to_string()))?;
            let iface: String = dev.get_property("Interface").unwrap_or_default();
            let dtype_num: u32 = dev.get_property("DeviceType").unwrap_or(0);
            let state: u32 = dev.get_property("State").unwrap_or(0);
            out.push(NmDeviceInfo {
                path: path.to_string(),
                interface: iface,
                device_type: map_nm_device_type(dtype_num),
                state,
            });
        }
        Ok(out)
    }

    /// List saved NetworkManager connections (read-only).
    pub fn list_nm_connections(&self) -> Result<Vec<ConnectionProfile>> {
        let conn = Self::system_bus()?;
        let settings = Self::settings_proxy(&conn)?;
        let paths: Vec<OwnedObjectPath> = settings
            .call("ListConnections", &())
            .map_err(|e| NetworkError::Dbus(e.to_string()))?;
        let active = self.active_uuid_map(&conn).unwrap_or_default();
        let mut profiles = Vec::new();
        for path in paths {
            match self.profile_from_path(&conn, &path, &active) {
                Ok(Some(p)) => profiles.push(p),
                Ok(None) => {}
                Err(e) => debug!(error = %e, "skipping NM connection"),
            }
        }
        Ok(profiles)
    }

    fn active_uuid_map(&self, conn: &Connection) -> Result<HashMap<String, String>> {
        let nm = Self::nm_proxy(conn)?;
        let paths: Vec<OwnedObjectPath> = nm
            .get_property("ActiveConnections")
            .map_err(|e| NetworkError::Dbus(e.to_string()))?;
        let mut map = HashMap::new();
        for path in paths {
            let active = Proxy::new(
                conn,
                NM_DEST,
                path.as_str(),
                "org.freedesktop.NetworkManager.Connection.Active",
            )
            .map_err(|e| NetworkError::Dbus(e.to_string()))?;
            let uuid: String = active.get_property("Uuid").unwrap_or_default();
            let devices: Vec<OwnedObjectPath> = active.get_property("Devices").unwrap_or_default();
            let iface = devices
                .first()
                .and_then(|d| {
                    Proxy::new(
                        conn,
                        NM_DEST,
                        d.as_str(),
                        "org.freedesktop.NetworkManager.Device",
                    )
                    .ok()
                    .and_then(|p| p.get_property::<String>("Interface").ok())
                })
                .unwrap_or_default();
            if !uuid.is_empty() {
                map.insert(uuid, iface);
            }
        }
        Ok(map)
    }

    fn profile_from_path(
        &self,
        conn: &Connection,
        path: &OwnedObjectPath,
        active: &HashMap<String, String>,
    ) -> Result<Option<ConnectionProfile>> {
        let sc = Proxy::new(
            conn,
            NM_DEST,
            path.as_str(),
            "org.freedesktop.NetworkManager.Settings.Connection",
        )
        .map_err(|e| NetworkError::Dbus(e.to_string()))?;
        let settings: HashMap<String, HashMap<String, OwnedValue>> = sc
            .call("GetSettings", &())
            .map_err(|e| NetworkError::Dbus(e.to_string()))?;
        let Some(connection) = settings.get("connection") else {
            return Ok(None);
        };
        let id_str = dict_string(connection, "id");
        let uuid_str = dict_string(connection, "uuid");
        let type_str = dict_string(connection, "type").unwrap_or_default();
        let (Some(uuid_str), Some(id_str)) = (uuid_str, id_str) else {
            return Ok(None);
        };
        let Ok(uuid) = Uuid::parse_str(&uuid_str) else {
            return Ok(None);
        };
        let dtype = map_connection_type(&type_str);
        if !is_interesting_type(&type_str, dtype) {
            return Ok(None);
        }
        let is_active = active.contains_key(&uuid_str);
        let interface = active.get(&uuid_str).cloned().filter(|s| !s.is_empty());
        let mut profile = ConnectionProfile::new(uuid, id_str);
        profile.device_type = dtype;
        profile.interface = interface;
        profile.is_active = is_active;
        profile.is_saved = true;
        let nm_metered = dict_u32(connection, "metered").unwrap_or(0);
        let inferred_category = match nm_metered {
            1 | 3 => ConnectionCategory::Limited, // NM_METERED_YES / NM_METERED_GUESS_YES
            _ => ConnectionCategory::Unlimited,
        };
        profile.category = self
            .category_overrides
            .get(&uuid)
            .copied()
            .unwrap_or(inferred_category);
        profile.priority = self.priority_overrides.get(&uuid).copied().unwrap_or(100);
        if let Some(wireless) = settings.get("802-11-wireless") {
            profile.ssid = dict_ssid(wireless, "ssid");
        }
        Ok(Some(profile))
    }

    /// Activate a connection — gated by `live_mode`.
    pub fn activate_connection(&self, connection_uuid: &Uuid) -> Result<bool> {
        if !self.live_mode {
            warn!("activate_connection blocked — live_mode disabled");
            return Err(NetworkError::LiveModeDisabled);
        }
        let conn = Self::system_bus()?;
        let settings = Self::settings_proxy(&conn)?;
        let paths: Vec<OwnedObjectPath> = settings
            .call("ListConnections", &())
            .map_err(|e| NetworkError::Dbus(e.to_string()))?;
        let mut target: Option<OwnedObjectPath> = None;
        for path in paths {
            if let Ok(Some(p)) = self.profile_from_path(&conn, &path, &HashMap::new()) {
                if p.id == *connection_uuid {
                    target = Some(path);
                    break;
                }
            }
        }
        let Some(connection_path) = target else {
            return Err(NetworkError::NotFound(connection_uuid.to_string()));
        };
        let nm = Self::nm_proxy(&conn)?;
        let empty = ObjectPath::try_from("/").map_err(|e| NetworkError::Dbus(e.to_string()))?;
        info!(%connection_uuid, "activating NetworkManager connection (live_mode)");
        let _: OwnedObjectPath = nm
            .call(
                "ActivateConnection",
                &(connection_path, empty.clone(), empty),
            )
            .map_err(|e| NetworkError::Dbus(e.to_string()))?;
        Ok(true)
    }

    /// Deactivate the first active Wi-Fi/Ethernet/Modem connection — gated by `live_mode`.
    /// Skips VPN tunnels, bridges, and loopback interfaces.
    pub fn deactivate_active(&self) -> Result<()> {
        if !self.live_mode {
            warn!("deactivate_active blocked — live_mode disabled");
            return Err(NetworkError::LiveModeDisabled);
        }
        let conn = Self::system_bus()?;
        let nm = Self::nm_proxy(&conn)?;
        let actives: Vec<OwnedObjectPath> = nm
            .get_property("ActiveConnections")
            .map_err(|e| NetworkError::Dbus(e.to_string()))?;
        for path in actives {
            let active = Proxy::new(
                &conn,
                NM_DEST,
                path.as_str(),
                "org.freedesktop.NetworkManager.Connection.Active",
            )
            .map_err(|e| NetworkError::Dbus(e.to_string()))?;
            let ctype: String = active.get_property("Type").unwrap_or_default();
            let dtype = map_connection_type(&ctype);
            if !is_interesting_type(&ctype, dtype) {
                continue;
            }
            info!(connection_type = %ctype, "deactivating NetworkManager connection (live_mode)");
            let _: () = nm
                .call("DeactivateConnection", &path)
                .map_err(|e| NetworkError::Dbus(e.to_string()))?;
            return Ok(());
        }
        Ok(())
    }
}

impl NetworkService for NmBackend {
    fn list_adapters(&self) -> Result<Vec<AdapterInfo>> {
        Ok(self
            .detector
            .list_adapters()
            .into_iter()
            .filter(|a| a.device_type != DeviceType::Loopback)
            .collect())
    }

    fn list_connections(&self) -> Result<Vec<ConnectionProfile>> {
        match self.list_nm_connections() {
            Ok(list) => Ok(list),
            Err(e) => {
                debug!(error = %e, "NM list_connections failed; returning empty");
                Ok(Vec::new())
            }
        }
    }

    fn get_active(&self) -> Result<Option<ConnectionProfile>> {
        Ok(self
            .list_connections()?
            .into_iter()
            .find(|p| p.is_active && p.device_type != DeviceType::Loopback))
    }

    fn connect(&mut self, connection_id: &Uuid) -> Result<bool> {
        self.activate_connection(connection_id)
    }

    fn disconnect(&mut self) -> Result<()> {
        self.deactivate_active()
    }

    fn mode(&self) -> &str {
        if self.live_mode {
            "nm-live"
        } else {
            "nm-readonly"
        }
    }
}

#[derive(Debug, Clone)]
pub struct NmDeviceInfo {
    pub path: String,
    pub interface: String,
    pub device_type: DeviceType,
    pub state: u32,
}

fn map_nm_device_type(t: u32) -> DeviceType {
    match t {
        1 => DeviceType::Ethernet,
        2 => DeviceType::Wifi,
        8 => DeviceType::Modem,
        _ => DeviceType::Unknown,
    }
}

fn map_connection_type(t: &str) -> DeviceType {
    match t {
        "802-11-wireless" | "wifi" => DeviceType::Wifi,
        "802-3-ethernet" | "ethernet" => DeviceType::Ethernet,
        "gsm" | "cdma" => DeviceType::Modem,
        "bridge" => DeviceType::Bridge,
        "loopback" => DeviceType::Loopback,
        _ => DeviceType::Unknown,
    }
}

fn is_interesting_type(type_str: &str, dtype: DeviceType) -> bool {
    matches!(
        dtype,
        DeviceType::Wifi | DeviceType::Ethernet | DeviceType::Modem | DeviceType::UsbTether
    ) || matches!(
        type_str,
        "802-11-wireless" | "802-3-ethernet" | "gsm" | "cdma" | "wifi" | "ethernet"
    )
}

fn dict_u32(map: &HashMap<String, OwnedValue>, key: &str) -> Option<u32> {
    let value = map.get(key)?;
    u32::try_from(value.clone()).ok().or_else(|| {
        i32::try_from(value.clone())
            .ok()
            .and_then(|v| u32::try_from(v).ok())
    })
}

fn dict_string(map: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    let value = map.get(key)?;
    <String>::try_from(value.clone()).ok()
}

fn dict_ssid(map: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    let value = map.get(key)?;
    if let Ok(bytes) = <Vec<u8>>::try_from(value.clone()) {
        return Some(String::from_utf8_lossy(&bytes).into_owned());
    }
    dict_string(map, key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_mode_gates_mutations() {
        let nm = NmBackend::new();
        assert!(!nm.live_mode());
        let err = nm.activate_connection(&Uuid::nil()).expect_err("must gate");
        assert!(matches!(err, NetworkError::LiveModeDisabled));
    }

    #[test]
    fn mode_labels() {
        assert_eq!(NmBackend::new().mode(), "nm-readonly");
        assert_eq!(NmBackend::new().with_live_mode(true).mode(), "nm-live");
    }
}
