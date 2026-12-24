//! Async Unix-stream IPC server helpers.

use std::future::Future;
use std::path::Path;
use std::sync::Arc;

use tokio::net::{UnixListener, UnixStream};
use tracing::{debug, warn};

use crate::error::{IpcError, Result};
use crate::framing::{read_request, write_response};
use crate::lock::InstanceLock;
use crate::paths::{remove_stale_socket, IpcPaths};
use crate::protocol::{Request, Response};

/// Bound listener plus single-instance lock.
pub struct IpcServer {
    pub listener: UnixListener,
    pub paths: IpcPaths,
    _lock: InstanceLock,
}

impl IpcServer {
    /// Bind the default XDG runtime socket after acquiring the instance lock.
    pub async fn bind_default() -> Result<Self> {
        let paths = IpcPaths::default_paths()?;
        Self::bind(paths).await
    }

    /// Bind a custom runtime directory (tests).
    pub async fn bind(paths: IpcPaths) -> Result<Self> {
        paths.ensure_runtime_dir()?;
        let _lock = InstanceLock::acquire(&paths.lock_path)?;
        remove_stale_socket(&paths.socket_path)?;
        let listener = UnixListener::bind(&paths.socket_path)?;
        paths.chmod_socket()?;
        Ok(Self {
            listener,
            paths,
            _lock,
        })
    }

    pub fn socket_path(&self) -> &Path {
        &self.paths.socket_path
    }

    /// Accept loop: each connection is handled by `handler` and answered once.
    pub async fn serve<F, Fut>(self, handler: F) -> Result<()>
    where
        F: Fn(Request) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Response> + Send + 'static,
    {
        let handler = Arc::new(handler);
        loop {
            let (stream, _) = self.listener.accept().await?;
            let handler = Arc::clone(&handler);
            tokio::spawn(async move {
                if let Err(e) = handle_connection(stream, handler.as_ref()).await {
                    if !matches!(e, IpcError::ConnectionClosed) {
                        warn!(error = %e, "IPC connection error");
                    }
                }
            });
        }
    }
}

async fn handle_connection<F, Fut>(mut stream: UnixStream, handler: &F) -> Result<()>
where
    F: Fn(Request) -> Fut,
    Fut: Future<Output = Response>,
{
    loop {
        let req = match read_request(&mut stream).await {
            Ok(r) => r,
            Err(IpcError::ConnectionClosed) => return Ok(()),
            Err(IpcError::Validation(msg)) => {
                let resp = Response::err("invalid_request", msg);
                write_response(&mut stream, &resp).await?;
                continue;
            }
            Err(e) => return Err(e),
        };
        debug!(?req, "IPC request");
        let resp = handler(req).await;
        write_response(&mut stream, &resp).await?;
        if matches!(resp, Response::Ok { .. }) {
            // Keep connection open for pipelined clients; shutdown is handled by caller.
        }
    }
}

/// Handle a single request/response on an already-accepted stream (tests / custom loops).
pub async fn serve_one<F, Fut>(mut stream: UnixStream, handler: F) -> Result<()>
where
    F: FnOnce(Request) -> Fut,
    Fut: Future<Output = Response>,
{
    let req = match read_request(&mut stream).await {
        Ok(r) => r,
        Err(IpcError::Validation(msg)) => {
            write_response(&mut stream, &Response::err("invalid_request", msg)).await?;
            return Ok(());
        }
        Err(e) => return Err(e),
    };
    let resp = handler(req).await;
    write_response(&mut stream, &resp).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::IpcClient;
    use crate::protocol::Request;
    use tempfile::tempdir;

    #[tokio::test]
    async fn client_server_over_temp_socket() {
        let dir = tempdir().unwrap();
        let paths = IpcPaths::from_runtime_dir(dir.path().to_path_buf());
        let server = IpcServer::bind(paths.clone()).await.unwrap();
        let sock = server.socket_path().to_path_buf();

        let meta = std::fs::metadata(&sock).unwrap();
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);

        tokio::spawn(async move {
            let (stream, _) = server.listener.accept().await.unwrap();
            serve_one(stream, |_req| async { Response::ok("pong") })
                .await
                .unwrap();
        });

        // Give the accept task a tick.
        tokio::task::yield_now().await;
        let mut client = IpcClient::connect(&sock).await.unwrap();
        let resp = client.request(Request::Status).await.unwrap();
        assert_eq!(resp, Response::ok("pong"));
    }

    #[tokio::test]
    async fn rejects_malformed_on_wire() {
        use crate::framing::write_frame;
        use tokio::io::AsyncWriteExt;
        use tokio::net::UnixStream;

        let dir = tempdir().unwrap();
        let paths = IpcPaths::from_runtime_dir(dir.path().to_path_buf());
        let server = IpcServer::bind(paths.clone()).await.unwrap();
        let sock = server.socket_path().to_path_buf();

        tokio::spawn(async move {
            let (stream, _) = server.listener.accept().await.unwrap();
            serve_one(stream, |_req| async { Response::ok("unused") })
                .await
                .unwrap();
        });

        tokio::task::yield_now().await;
        let mut stream = UnixStream::connect(&sock).await.unwrap();
        write_frame(&mut stream, br#"{"cmd":"nope"}"#)
            .await
            .unwrap();
        stream.flush().await.unwrap();
        let resp = crate::framing::read_response(&mut stream).await.unwrap();
        assert!(resp.is_error());
    }
}
