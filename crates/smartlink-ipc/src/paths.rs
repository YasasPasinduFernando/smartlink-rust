//! Runtime socket and lock paths under XDG_RUNTIME_DIR.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use crate::error::{IpcError, Result};

const RUNTIME_SUBDIR: &str = "smartlink";
const SOCKET_NAME: &str = "smartlink.sock";
const LOCK_NAME: &str = "smartlink.lock";

/// Resolved IPC filesystem locations.
#[derive(Debug, Clone)]
pub struct IpcPaths {
    pub runtime_dir: PathBuf,
    pub socket_path: PathBuf,
    pub lock_path: PathBuf,
}

impl IpcPaths {
    /// Default paths: `$XDG_RUNTIME_DIR/smartlink/` (or `/tmp/smartlink-$UID/`).
    pub fn default_paths() -> Result<Self> {
        let runtime_dir = resolve_runtime_dir()?.join(RUNTIME_SUBDIR);
        Ok(Self::from_runtime_dir(runtime_dir))
    }

    /// Custom runtime directory (tests / overrides).
    pub fn from_runtime_dir(runtime_dir: PathBuf) -> Self {
        let socket_path = runtime_dir.join(SOCKET_NAME);
        let lock_path = runtime_dir.join(LOCK_NAME);
        Self {
            runtime_dir,
            socket_path,
            lock_path,
        }
    }

    /// Ensure the runtime directory exists with mode `0700`.
    pub fn ensure_runtime_dir(&self) -> Result<()> {
        fs::create_dir_all(&self.runtime_dir)?;
        let perms = fs::Permissions::from_mode(0o700);
        fs::set_permissions(&self.runtime_dir, perms)?;
        Ok(())
    }

    /// Apply `0600` permissions to the listening socket file.
    pub fn chmod_socket(&self) -> Result<()> {
        if self.socket_path.exists() {
            let perms = fs::Permissions::from_mode(0o600);
            fs::set_permissions(&self.socket_path, perms)?;
        }
        Ok(())
    }
}

fn resolve_runtime_dir() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        let path = PathBuf::from(dir);
        if !path.as_os_str().is_empty() {
            return Ok(path);
        }
    }
    let uid = unsafe { libc::getuid() };
    Ok(PathBuf::from(format!("/tmp/smartlink-{uid}")))
}

/// Remove a stale socket file if present (before bind).
pub fn remove_stale_socket(path: &std::path::Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(IpcError::Io(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn custom_runtime_paths() {
        let dir = tempdir().unwrap();
        let paths = IpcPaths::from_runtime_dir(dir.path().to_path_buf());
        assert!(paths.socket_path.ends_with("smartlink.sock"));
        assert!(paths.lock_path.ends_with("smartlink.lock"));
        paths.ensure_runtime_dir().unwrap();
        assert!(paths.runtime_dir.is_dir());
    }
}
