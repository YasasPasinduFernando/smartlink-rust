//! SmartLink CLI — talks to `smartlink-daemon` over Unix IPC.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use smartlink_core::AppConfig;
use smartlink_ipc::{DoctorReport, IpcClient, IpcError, IpcPaths, Request, Response};
use uuid::Uuid;

#[derive(Debug, Parser)]
#[command(name = "smartlink", about = "SmartLink network switching CLI", version)]
struct Cli {
    /// Emit machine-readable JSON on stdout.
    #[arg(long, global = true)]
    json: bool,

    /// Override IPC socket path.
    #[arg(long, global = true)]
    socket: Option<PathBuf>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Show current network status.
    Status,
    /// List known networks / profiles.
    Networks,
    /// Connect to a connection UUID.
    Connect { uuid: Uuid },
    /// Automatic switching controls.
    Auto {
        #[command(subcommand)]
        action: AutoAction,
    },
    /// Pause automatic switching.
    Pause,
    /// Resume automatic switching.
    Resume,
    /// Show data usage summary.
    Usage,
    /// Show recent switch history.
    History,
    /// Get or set configuration.
    Config {
        /// Optional path to a TOML file to apply (ConfigSet).
        #[arg(long)]
        set: Option<PathBuf>,
    },
    /// Diagnose daemon / environment (works when daemon is down).
    Doctor,
    /// Apply a simulation scenario (daemon must be in simulation mode).
    Simulate { scenario: String },
    /// Lock to a UUID, or unlock with --clear.
    Lock {
        uuid: Option<Uuid>,
        #[arg(long)]
        clear: bool,
    },
    /// Emergency override onto limited 5G / mobile data.
    Emergency5g,
    /// Ask the daemon to shut down.
    Shutdown,
    /// How to start the background daemon.
    Daemon,
}

#[derive(Debug, Subcommand)]
enum AutoAction {
    Enable,
    Disable,
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli).await {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(1)
        }
    }
}

async fn run(cli: Cli) -> Result<ExitCode, String> {
    if matches!(cli.command, Commands::Daemon) {
        print_daemon_help(cli.json);
        return Ok(ExitCode::SUCCESS);
    }

    if matches!(cli.command, Commands::Doctor) {
        return doctor(cli.json, cli.socket.as_deref()).await;
    }

    let req = match build_request(&cli.command)? {
        Some(r) => r,
        None => return Ok(ExitCode::SUCCESS),
    };

    let mut client = connect(cli.socket.as_deref()).await.map_err(|e| match e {
        IpcError::DaemonDown(path) => format!(
            "SmartLink daemon is not running (no socket at {path}).\n\
             Start it with: smartlink-daemon\n\
             Or: systemctl --user start smartlink-daemon"
        ),
        other => other.to_string(),
    })?;

    let resp = client.request(req).await.map_err(|e| e.to_string())?;
    print_response(&resp, cli.json)?;
    Ok(exit_for_response(&resp))
}

fn build_request(cmd: &Commands) -> Result<Option<Request>, String> {
    Ok(Some(match cmd {
        Commands::Status => Request::Status,
        Commands::Networks => Request::Networks,
        Commands::Connect { uuid } => Request::Connect { uuid: *uuid },
        Commands::Auto { action } => match action {
            AutoAction::Enable => Request::AutoEnable,
            AutoAction::Disable => Request::AutoDisable,
        },
        Commands::Pause => Request::Pause,
        Commands::Resume => Request::Resume,
        Commands::Usage => Request::Usage,
        Commands::History => Request::History,
        Commands::Config { set } => {
            if let Some(path) = set {
                let text =
                    std::fs::read_to_string(path).map_err(|e| format!("read config: {e}"))?;
                let config =
                    AppConfig::from_toml_str(&text).map_err(|e| format!("parse config: {e}"))?;
                Request::ConfigSet { config }
            } else {
                Request::ConfigGet
            }
        }
        Commands::Simulate { scenario } => Request::Simulate {
            scenario: scenario.clone(),
        },
        Commands::Lock { uuid, clear } => {
            if *clear {
                Request::Lock { uuid: None }
            } else {
                Request::Lock {
                    uuid: Some(uuid.ok_or("lock requires a UUID or --clear")?),
                }
            }
        }
        Commands::Emergency5g => Request::Emergency5g,
        Commands::Shutdown => Request::Shutdown,
        Commands::Doctor | Commands::Daemon => return Ok(None),
    }))
}

async fn connect(socket: Option<&std::path::Path>) -> smartlink_ipc::Result<IpcClient> {
    match socket {
        Some(path) => IpcClient::connect(path).await,
        None => IpcClient::connect_default().await,
    }
}

async fn doctor(json: bool, socket: Option<&std::path::Path>) -> Result<ExitCode, String> {
    let paths = match socket {
        Some(sock) => {
            let runtime = sock.parent().unwrap_or_else(|| std::path::Path::new("."));
            IpcPaths::from_runtime_dir(runtime.to_path_buf())
        }
        None => IpcPaths::default_paths().map_err(|e| e.to_string())?,
    };

    let mut report = DoctorReport {
        daemon_reachable: false,
        socket_path: paths.socket_path.display().to_string(),
        lock_path: paths.lock_path.display().to_string(),
        config_ok: true,
        mode: "unknown".into(),
        issues: Vec::new(),
        notes: Vec::new(),
    };

    if !paths.socket_path.exists() {
        report
            .issues
            .push("daemon socket missing — is smartlink-daemon running?".into());
    }

    match AppConfig::load_default() {
        Ok(_) => report.notes.push("config loadable from XDG path".into()),
        Err(e) => {
            report.config_ok = false;
            report.issues.push(format!("config error: {e}"));
        }
    }

    match IpcClient::connect(&paths.socket_path).await {
        Ok(mut client) => match client.request(Request::Doctor).await {
            Ok(Response::Doctor { report: remote }) => {
                report = remote;
                report.daemon_reachable = true;
            }
            Ok(other) => {
                report.daemon_reachable = true;
                report
                    .notes
                    .push(format!("unexpected doctor reply: {other:?}"));
            }
            Err(e) => report.issues.push(format!("doctor RPC failed: {e}")),
        },
        Err(IpcError::DaemonDown(_)) => {
            report
                .notes
                .push("local diagnosis only (daemon unreachable)".into());
        }
        Err(e) => report.issues.push(format!("connect error: {e}")),
    }

    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
        );
    } else {
        println!("SmartLink doctor");
        println!("  socket:  {}", report.socket_path);
        println!("  lock:    {}", report.lock_path);
        println!(
            "  daemon:  {}",
            if report.daemon_reachable {
                "reachable"
            } else {
                "down"
            }
        );
        println!(
            "  config:  {}",
            if report.config_ok { "ok" } else { "error" }
        );
        println!("  mode:    {}", report.mode);
        for n in &report.notes {
            println!("  note:    {n}");
        }
        for i in &report.issues {
            println!("  issue:   {i}");
        }
        if report.healthy() {
            println!("Result: OK");
        } else {
            println!("Result: PROBLEMS FOUND");
        }
    }

    Ok(if report.healthy() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}

fn print_daemon_help(json: bool) {
    let msg = "Start the daemon with:\n  \
        smartlink-daemon\n  \
        smartlink-daemon --simulate\n  \
        systemctl --user enable --now smartlink-daemon\n\n\
        Live NetworkManager mutations require:\n  \
        smartlink-daemon --live   # and dry_run=false in settings.toml";
    if json {
        println!("{}", serde_json::json!({ "message": msg }));
    } else {
        println!("{msg}");
    }
}

fn print_response(resp: &Response, json: bool) -> Result<(), String> {
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(resp).map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    match resp {
        Response::Ok { message } => {
            if !message.is_empty() {
                println!("{message}");
            }
        }
        Response::Status { status } => {
            let active = status
                .active_connection
                .as_ref()
                .map(|c| c.name.as_str())
                .unwrap_or("—");
            println!("active:      {active}");
            println!(
                "auto:        {}{}",
                if status.auto_switch_enabled {
                    "on"
                } else {
                    "off"
                },
                if status.auto_switch_paused {
                    " (paused)"
                } else {
                    ""
                }
            );
            println!(
                "mode:        {}{}",
                if status.simulation {
                    "simulation"
                } else {
                    "live-path"
                },
                if status.dry_run { " dry-run" } else { "" }
            );
            if let Some(m) = &status.latest_measurement {
                println!(
                    "speed:       {:?} Mbps down / {:?} up",
                    m.download_mbps, m.upload_mbps
                );
                println!("reachability:{:?}", m.reachability);
            }
            if !status.message.is_empty() {
                println!("message:     {}", status.message);
            }
        }
        Response::Networks { networks } => {
            for n in networks {
                let mark = if n.is_active { "*" } else { " " };
                println!(
                    "{mark} {}  {}  {:?}  prio={}",
                    n.id, n.name, n.category, n.priority
                );
            }
        }
        Response::Usage { usage } => {
            println!(
                "{}",
                serde_json::to_string_pretty(usage).unwrap_or_default()
            );
        }
        Response::History { events } => {
            for e in events {
                println!(
                    "{}  {:?}  success={}  {}",
                    e.timestamp.to_rfc3339(),
                    e.reason,
                    e.success,
                    e.detail
                );
            }
        }
        Response::Config { config } => {
            print!("{}", config.to_toml_string().map_err(|e| e.to_string())?);
        }
        Response::Doctor { report } => {
            println!(
                "{}",
                serde_json::to_string_pretty(report).unwrap_or_default()
            );
        }
        Response::Error { code, message } => {
            eprintln!("error [{code}]: {message}");
        }
    }
    Ok(())
}

fn exit_for_response(resp: &Response) -> ExitCode {
    match resp {
        Response::Error { .. } => ExitCode::from(1),
        _ => ExitCode::SUCCESS,
    }
}
