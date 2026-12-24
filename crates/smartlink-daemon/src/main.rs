//! SmartLink daemon — switching engine, quality monitor, and IPC server.
//!
//! Safety: never mutates real networks unless `--live` is set AND
//! `config.dry_run = false`. Default mode is simulation.
//!
//! systemd: use `Type=simple` (see packaging/systemd/smartlink-daemon.service).
//! sd_notify READY=1 is intentionally not required.

mod backend;
mod state;
mod suspend;

use std::sync::Arc;
use std::time::Duration;

use clap::Parser;
use smartlink_ipc::{IpcPaths, IpcServer, Response};
use tokio::sync::{Mutex, Notify};
use tracing::{info, warn};

use crate::backend::RunMode;
use crate::state::{load_config, open_db, DaemonState, SharedState};

#[derive(Debug, Parser)]
#[command(name = "smartlink-daemon", about = "SmartLink background daemon")]
struct Args {
    /// Enable live NetworkManager mutations (also requires dry_run=false in config).
    #[arg(long)]
    live: bool,

    /// Force simulation backend (default-safe).
    #[arg(long)]
    simulate: bool,

    /// Force dry-run NM discovery without mutations.
    #[arg(long)]
    dry_run: bool,

    /// Override IPC runtime directory (contains smartlink.sock).
    #[arg(long)]
    runtime_dir: Option<std::path::PathBuf>,

    /// Log verbosity (info, debug, trace).
    #[arg(long, default_value = "info")]
    log: String,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    init_tracing(&args.log);

    // Minimal runtime: current_thread is enough for IPC + timer loop.
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    rt.block_on(async_main(args))
}

fn init_tracing(level: &str) {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(level));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .init();
}

async fn async_main(args: Args) -> Result<(), Box<dyn std::error::Error>> {
    let (mut config, config_path) = load_config();
    if args.dry_run {
        config.dry_run = true;
    }
    if args.simulate {
        config.simulation_mode = true;
    }

    let mode = RunMode::resolve(
        args.live,
        args.simulate || config.simulation_mode,
        config.simulation_mode,
        config.dry_run,
        !args.live && !args.dry_run,
    );

    if matches!(mode, RunMode::Live) {
        warn!("LIVE MODE: NetworkManager mutations are enabled");
    } else {
        info!(
            mode = mode.as_str(),
            "starting in safe mode (no live NM mutations)"
        );
    }

    let shutdown = Arc::new(Notify::new());
    let db = open_db();
    let state = Arc::new(Mutex::new(DaemonState::new(
        config,
        config_path,
        mode,
        db,
        Arc::clone(&shutdown),
    )));

    // Control loop
    {
        let state = Arc::clone(&state);
        let shutdown = Arc::clone(&shutdown);
        tokio::spawn(async move {
            control_loop(state, shutdown).await;
        });
    }

    // Optional suspend awareness
    suspend::spawn_logind_listener(Arc::clone(&state), Arc::clone(&shutdown));

    // IPC server
    let paths = match args.runtime_dir {
        Some(dir) => IpcPaths::from_runtime_dir(dir),
        None => IpcPaths::default_paths()?,
    };
    let server = IpcServer::bind(paths).await?;
    info!(socket = %server.socket_path().display(), "IPC listening");

    let ipc_state = Arc::clone(&state);
    let ipc_shutdown = Arc::clone(&shutdown);
    let ipc_task = tokio::spawn(async move {
        serve_ipc(server, ipc_state, ipc_shutdown).await;
    });

    // Signal handling
    wait_for_shutdown(Arc::clone(&shutdown)).await;
    info!("graceful shutdown");
    {
        let mut st = state.lock().await;
        st.shutting_down = true;
    }
    // Give IPC a moment; abort if needed.
    tokio::time::sleep(Duration::from_millis(50)).await;
    ipc_task.abort();
    Ok(())
}

async fn control_loop(state: SharedState, shutdown: Arc<Notify>) {
    loop {
        let interval = {
            let mut st = state.lock().await;
            if st.shutting_down {
                break;
            }
            st.tick();
            adaptive_interval_secs(&st)
        };
        tokio::select! {
            _ = shutdown.notified() => break,
            _ = tokio::time::sleep(Duration::from_secs_f64(interval)) => {}
        }
    }
}

fn adaptive_interval_secs(st: &DaemonState) -> f64 {
    let mon = &st.config.monitoring;
    if st.engine.paused || st.suspended {
        return mon.interval_seconds.max(5.0);
    }
    // Faster checks when auto-switching and recently degraded.
    if st.last_decision_detail.contains("low") || st.last_decision_detail.contains("unreachable") {
        return mon.lightweight_check_interval_seconds.max(1.0);
    }
    mon.interval_seconds.max(1.0)
}

async fn serve_ipc(server: IpcServer, state: SharedState, shutdown: Arc<Notify>) {
    loop {
        tokio::select! {
            _ = shutdown.notified() => break,
            accept = server.listener.accept() => {
                match accept {
                    Ok((stream, _)) => {
                        let state = Arc::clone(&state);
                        tokio::spawn(async move {
                            let _ = handle_client(stream, state).await;
                        });
                    }
                    Err(e) => {
                        warn!(error = %e, "IPC accept failed");
                        break;
                    }
                }
            }
        }
    }
}

async fn handle_client(mut stream: tokio::net::UnixStream, state: SharedState) {
    use smartlink_ipc::framing::{read_request, write_response};
    use smartlink_ipc::IpcError;

    loop {
        let req = match read_request(&mut stream).await {
            Ok(r) => r,
            Err(IpcError::ConnectionClosed) => break,
            Err(IpcError::Validation(msg)) => {
                let _ = write_response(&mut stream, &Response::err("invalid_request", msg)).await;
                continue;
            }
            Err(_) => break,
        };
        let resp = {
            let mut st = state.lock().await;
            st.handle_request(req)
        };
        if write_response(&mut stream, &resp).await.is_err() {
            break;
        }
        if matches!(resp, Response::Ok { message } if message == "shutting down") {
            break;
        }
    }
}

async fn wait_for_shutdown(shutdown: Arc<Notify>) {
    let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .expect("SIGTERM handler");
    let mut sigint = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())
        .expect("SIGINT handler");
    tokio::select! {
        _ = sigterm.recv() => info!("received SIGTERM"),
        _ = sigint.recv() => info!("received SIGINT"),
        _ = shutdown.notified() => info!("shutdown requested via IPC"),
    }
    shutdown.notify_waiters();
}

#[cfg(test)]
mod tests {
    use super::*;
    use smartlink_core::SwitchingConfig;
    use smartlink_network::{connection_id, keys, NetworkService, SimulationBackend};
    use smartlink_policy::{SwitchAction, SwitchingEngine};
    use std::collections::HashMap;
    use std::time::Instant;

    /// Scenario A: healthy unlimited stays on Primary Unlimited.
    #[test]
    fn scenario_a_stays_on_unlimited() {
        let sim = SimulationBackend::demo();
        let mut engine = SwitchingEngine::new(SwitchingConfig {
            cooldown_seconds: 0.0,
            ..Default::default()
        });
        let profiles = NetworkService::list_connections(&sim).unwrap();
        let mut measurements = HashMap::new();
        for key in [
            keys::PRIMARY_UNLIMITED,
            keys::SECONDARY_UNLIMITED,
            keys::LIMITED_5G,
        ] {
            let m = sim.measure(Some(key));
            measurements.insert(m.connection_id, m);
        }
        let decision = engine.evaluate(&profiles, &measurements, Instant::now());
        assert_eq!(decision.action, SwitchAction::Stay);
        assert!(decision.detail.contains("acceptable"));
        let active = NetworkService::get_active(&sim).unwrap().unwrap();
        assert_eq!(active.id, connection_id(keys::PRIMARY_UNLIMITED));
    }

    #[test]
    fn run_mode_never_live_without_flag() {
        assert_ne!(
            RunMode::resolve(false, false, false, false, true),
            RunMode::Live
        );
        assert_eq!(
            RunMode::resolve(true, false, false, true, false),
            RunMode::DryRun
        );
    }
}
