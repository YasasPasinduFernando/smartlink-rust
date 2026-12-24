//! Async IPC client for talking to the SmartLink daemon.

use std::path::{Path, PathBuf};

use tokio::net::UnixStream;

use crate::error::{IpcError, Result};
use crate::framing::{read_response, write_request};
use crate::paths::IpcPaths;
use crate::protocol::{Request, Response};

/// Client connected to a SmartLink daemon Unix socket.
pub struct IpcClient {
    stream: UnixStream,
    socket_path: PathBuf,
}

impl IpcClient {
    /// Connect to the default XDG runtime socket.
    pub async fn connect_default() -> Result<Self> {
        let paths = IpcPaths::default_paths()?;
        Self::connect(&paths.socket_path).await
    }

    /// Connect to an explicit socket path.
    pub async fn connect(socket_path: impl AsRef<Path>) -> Result<Self> {
        let socket_path = socket_path.as_ref().to_path_buf();
        if !socket_path.exists() {
            return Err(IpcError::DaemonDown(socket_path.display().to_string()));
        }
        let stream = UnixStream::connect(&socket_path).await.map_err(|e| {
            if e.kind() == std::io::ErrorKind::ConnectionRefused
                || e.kind() == std::io::ErrorKind::NotFound
            {
                IpcError::DaemonDown(socket_path.display().to_string())
            } else {
                IpcError::Io(e)
            }
        })?;
        Ok(Self {
            stream,
            socket_path,
        })
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    /// Send a request and wait for a single response.
    pub async fn request(&mut self, req: Request) -> Result<Response> {
        req.validate().map_err(IpcError::Validation)?;
        write_request(&mut self.stream, &req).await?;
        read_response(&mut self.stream).await
    }
}

/// Convenience one-shot request against the default socket.
pub async fn call_default(req: Request) -> Result<Response> {
    let mut client = IpcClient::connect_default().await?;
    client.request(req).await
}
