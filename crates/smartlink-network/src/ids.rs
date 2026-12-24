//! Stable UUID helpers for simulation / string connection keys.

use uuid::Uuid;

/// DNS namespace used to derive deterministic SmartLink connection UUIDs.
pub fn smartlink_namespace() -> Uuid {
    Uuid::NAMESPACE_DNS
}

/// Derive a stable UUID from a human-readable connection key (e.g. `primary-unlimited`).
pub fn connection_id(key: &str) -> Uuid {
    Uuid::new_v5(
        &smartlink_namespace(),
        format!("smartlink.connection.{key}").as_bytes(),
    )
}

/// Well-known simulation keys.
pub mod keys {
    pub const PRIMARY_UNLIMITED: &str = "primary-unlimited";
    pub const SECONDARY_UNLIMITED: &str = "secondary-unlimited";
    pub const LIMITED_5G: &str = "limited-5g";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stable_ids_are_deterministic() {
        assert_eq!(
            connection_id(keys::PRIMARY_UNLIMITED),
            connection_id("primary-unlimited")
        );
        assert_ne!(
            connection_id(keys::PRIMARY_UNLIMITED),
            connection_id(keys::LIMITED_5G)
        );
    }
}
