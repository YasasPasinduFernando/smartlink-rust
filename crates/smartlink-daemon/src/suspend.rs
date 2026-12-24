//! Optional logind PrepareForSleep listener (pause probes while suspended).

use std::sync::Arc;

use futures_util::StreamExt;
use tokio::sync::{Mutex, Notify};
use tracing::{debug, info, warn};

use crate::state::DaemonState;

/// Spawn a background task that listens for `PrepareForSleep` on logind.
///
/// If the system bus or logind is unavailable, the task exits quietly.
pub fn spawn_logind_listener(state: Arc<Mutex<DaemonState>>, shutdown: Arc<Notify>) {
    tokio::spawn(async move {
        match run_logind_loop(state, shutdown).await {
            Ok(()) => debug!("logind suspend listener stopped"),
            Err(e) => debug!(error = %e, "logind suspend listener unavailable"),
        }
    });
}

async fn run_logind_loop(
    state: Arc<Mutex<DaemonState>>,
    shutdown: Arc<Notify>,
) -> Result<(), String> {
    let conn = zbus::Connection::system()
        .await
        .map_err(|e| e.to_string())?;

    let proxy = zbus::Proxy::new(
        &conn,
        "org.freedesktop.login1",
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )
    .await
    .map_err(|e| e.to_string())?;

    let mut signal = proxy
        .receive_signal("PrepareForSleep")
        .await
        .map_err(|e| e.to_string())?;

    info!("listening for logind PrepareForSleep");

    loop {
        tokio::select! {
            _ = shutdown.notified() => break,
            msg = signal.next() => {
                let Some(msg) = msg else { break; };
                match parse_prepare_for_sleep(&msg) {
                    Ok(true) => {
                        info!("system preparing for sleep — pausing probes");
                        let mut st = state.lock().await;
                        st.suspended = true;
                        st.probes_paused = true;
                    }
                    Ok(false) => {
                        info!("system resumed from sleep — resuming probes");
                        let mut st = state.lock().await;
                        st.suspended = false;
                        st.probes_paused = false;
                    }
                    Err(e) => warn!(error = %e, "failed to parse PrepareForSleep"),
                }
            }
        }
    }
    Ok(())
}

fn parse_prepare_for_sleep(msg: &zbus::Message) -> Result<bool, String> {
    let preparing: bool = msg.body().deserialize().map_err(|e| e.to_string())?;
    Ok(preparing)
}
