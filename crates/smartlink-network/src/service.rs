//! Network service trait — fuller API than the policy `NetworkBackend` port.

use smartlink_core::{AdapterInfo, ConnectionProfile};
use uuid::Uuid;

use crate::error::Result;

/// Primary network control surface used by simulation, dry-run, and NM backends.
///
/// Policy crate defines a narrower `NetworkBackend` port to avoid circular deps;
/// adapters can bridge this trait into that port.
pub trait NetworkService: Send {
    fn list_adapters(&self) -> Result<Vec<AdapterInfo>>;
    fn list_connections(&self) -> Result<Vec<ConnectionProfile>>;
    fn get_active(&self) -> Result<Option<ConnectionProfile>>;
    fn connect(&mut self, connection_id: &Uuid) -> Result<bool>;
    fn disconnect(&mut self) -> Result<()>;

    /// Switch exclusively with optional rollback to the previous connection.
    /// Returns `(success, rolled_back)`.
    fn switch_to(
        &mut self,
        connection_id: &Uuid,
        rollback_to: Option<&Uuid>,
    ) -> Result<(bool, bool)> {
        let previous = match rollback_to {
            Some(id) => Some(*id),
            None => self.get_active()?.map(|p| p.id),
        };
        let ok = self.connect(connection_id)?;
        if ok {
            return Ok((true, false));
        }
        if let Some(prev) = previous {
            if prev != *connection_id {
                let restored = self.connect(&prev).unwrap_or(false);
                return Ok((false, restored));
            }
        }
        Ok((false, false))
    }

    fn mode(&self) -> &str;
}
