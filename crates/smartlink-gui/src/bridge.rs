//! Background IPC poller. Heavy work stays off the GTK UI thread.

use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;
use std::time::Duration;

use smartlink_core::{AppConfig, ConnectionProfile, NetworkStatus, SwitchEvent};
use smartlink_ipc::{call_default, DoctorReport, IpcClient, Request, Response};
use tracing::{debug, warn};

/// Aggregated daemon view for the UI.
#[derive(Debug, Clone, Default)]
pub struct DaemonSnapshot {
    pub connected: bool,
    pub error: Option<String>,
    pub status: NetworkStatus,
    pub networks: Vec<ConnectionProfile>,
    pub usage: serde_json::Value,
    pub history: Vec<SwitchEvent>,
    pub config: AppConfig,
    pub doctor: DoctorReport,
}

/// Commands the UI sends to the bridge worker.
#[derive(Debug, Clone)]
pub enum GuiCommand {
    Refresh,
    Request(Request),
    Quit,
}

/// Updates delivered back to the GTK main loop.
#[derive(Debug, Clone)]
pub enum GuiUpdate {
    Snapshot(Box<DaemonSnapshot>),
    ActionResult { ok: bool, message: String },
}

/// Handle used by the UI to talk to the background IPC worker.
#[derive(Clone)]
pub struct BridgeHandle {
    tx: Sender<GuiCommand>,
}

impl BridgeHandle {
    pub fn send(&self, cmd: GuiCommand) {
        let _ = self.tx.send(cmd);
    }

    pub fn refresh(&self) {
        self.send(GuiCommand::Refresh);
    }

    pub fn request(&self, req: Request) {
        self.send(GuiCommand::Request(req));
    }

    pub fn quit(&self) {
        self.send(GuiCommand::Quit);
    }
}

/// Spawn the IPC worker thread. Returns a handle and a receiver for UI updates.
pub fn spawn_bridge() -> (BridgeHandle, Receiver<GuiUpdate>) {
    let (cmd_tx, cmd_rx) = mpsc::channel::<GuiCommand>();
    let (upd_tx, upd_rx) = mpsc::channel::<GuiUpdate>();

    thread::Builder::new()
        .name("smartlink-ipc".into())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    let _ = upd_tx.send(GuiUpdate::Snapshot(Box::new(DaemonSnapshot {
                        connected: false,
                        error: Some(format!("tokio runtime: {e}")),
                        ..Default::default()
                    })));
                    return;
                }
            };
            rt.block_on(worker_loop(cmd_rx, upd_tx));
        })
        .expect("spawn ipc worker");

    (BridgeHandle { tx: cmd_tx }, upd_rx)
}

async fn worker_loop(cmd_rx: Receiver<GuiCommand>, upd_tx: Sender<GuiUpdate>) {
    loop {
        // Block briefly so we can also idle-refresh if the UI is quiet.
        let cmd = match cmd_rx.recv_timeout(Duration::from_millis(100)) {
            Ok(c) => c,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };

        match cmd {
            GuiCommand::Quit => break,
            GuiCommand::Refresh => {
                let snap = fetch_snapshot().await;
                if upd_tx.send(GuiUpdate::Snapshot(Box::new(snap))).is_err() {
                    break;
                }
            }
            GuiCommand::Request(req) => {
                let (ok, message) = match call_default(req.clone()).await {
                    Ok(Response::Error { code, message }) => (false, format!("{code}: {message}")),
                    Ok(Response::Ok { message }) => (true, message),
                    Ok(other) => (true, format!("{other:?}")),
                    Err(e) => (false, e.to_string()),
                };
                let _ = upd_tx.send(GuiUpdate::ActionResult {
                    ok,
                    message: message.clone(),
                });
                debug!(ok, %message, "ipc action finished");
                // Refresh after mutating commands.
                let snap = fetch_snapshot().await;
                if upd_tx.send(GuiUpdate::Snapshot(Box::new(snap))).is_err() {
                    break;
                }
            }
        }
    }
}

async fn fetch_snapshot() -> DaemonSnapshot {
    let mut snap = DaemonSnapshot::default();
    let mut client = match IpcClient::connect_default().await {
        Ok(c) => c,
        Err(e) => {
            snap.connected = false;
            snap.error = Some(e.to_string());
            return snap;
        }
    };
    snap.connected = true;

    macro_rules! ask {
        ($req:expr) => {
            match client.request($req).await {
                Ok(r) => Some(r),
                Err(e) => {
                    warn!(error = %e, "ipc request failed");
                    snap.error = Some(e.to_string());
                    None
                }
            }
        };
    }

    if let Some(Response::Status { status }) = ask!(Request::Status) {
        snap.status = *status;
    }
    if let Some(Response::Networks { networks }) = ask!(Request::Networks) {
        snap.networks = networks;
    }
    if let Some(Response::Usage { usage }) = ask!(Request::Usage) {
        snap.usage = usage;
    }
    if let Some(Response::History { events }) = ask!(Request::History) {
        snap.history = events;
    }
    if let Some(Response::Config { config }) = ask!(Request::ConfigGet) {
        snap.config = *config;
    }
    if let Some(Response::Doctor { report }) = ask!(Request::Doctor) {
        snap.doctor = report;
    }

    snap
}

/// Drain pending updates without blocking (for glib timeout).
pub fn drain_updates(rx: &Receiver<GuiUpdate>) -> Vec<GuiUpdate> {
    let mut out = Vec::new();
    loop {
        match rx.try_recv() {
            Ok(u) => out.push(u),
            Err(TryRecvError::Empty) => break,
            Err(TryRecvError::Disconnected) => break,
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_default_disconnected() {
        let s = DaemonSnapshot::default();
        assert!(!s.connected);
        assert!(s.networks.is_empty());
    }
}
