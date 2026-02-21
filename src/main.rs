#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod ssh;
mod tray;
mod tunnel;

use std::path::PathBuf;
use std::time::Duration;

use anyhow::Context;
use clap::Parser;
use tokio::sync::mpsc;
use tracing::{error, info, warn};
use tracing_subscriber::prelude::*;

use tray::{Command, Status};

#[derive(Parser)]
#[command(name = "ssh-tunnel", about = "SSH local port forwarder")]
struct Cli {
    /// Path to config file (default: %LOCALAPPDATA%\ssh-tunnel\config.toml)
    #[arg(short, long)]
    config: Option<PathBuf>,
}

fn app_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("ssh-tunnel")
}

fn init_logging(log_dir: &std::path::Path) -> tracing_appender::non_blocking::WorkerGuard {
    use tracing_subscriber::EnvFilter;

    // Default: our code at INFO, everything else (russh internals etc.) at WARN.
    // Override at runtime with the RUST_LOG env var, e.g. RUST_LOG=debug.
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("ssh_tunnel=info,warn"));

    let file_appender = tracing_appender::rolling::daily(log_dir, "ssh-tunnel.log");
    let (file_writer, guard) = tracing_appender::non_blocking(file_appender);

    let file_layer = tracing_subscriber::fmt::layer()
        .with_writer(file_writer)
        .with_ansi(false);

    // In debug builds, also print to stderr so the console is useful
    #[cfg(debug_assertions)]
    {
        let stderr_layer = tracing_subscriber::fmt::layer().with_writer(std::io::stderr);
        tracing_subscriber::registry()
            .with(filter)
            .with(file_layer)
            .with(stderr_layer)
            .init();
    }

    #[cfg(not(debug_assertions))]
    {
        tracing_subscriber::registry()
            .with(filter)
            .with(file_layer)
            .init();
    }

    guard
}

fn main() {
    let cli = Cli::parse();

    let dir = app_dir();
    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("Failed to create app directory {}: {e}", dir.display());
        std::process::exit(1);
    }

    // Keep the guard alive for the entire process lifetime — dropping it flushes the log
    let _log_guard = init_logging(&dir);

    let config_path = cli.config.unwrap_or_else(|| dir.join("config.toml"));
    info!(path = %config_path.display(), "Loading config");

    let config = match config::load_config(&config_path)
        .with_context(|| format!("Failed to load {}", config_path.display()))
    {
        Ok(c) => c,
        Err(e) => {
            error!("{e:#}");
            std::process::exit(1);
        }
    };

    // Load the SSH key once here; it is reused across every reconnect.
    let key_path = config.server.private_key_path();
    let key = match ssh::SshKey::load(&key_path)
        .with_context(|| format!("Failed to load SSH key from {}", key_path.display()))
    {
        Ok(k) => k,
        Err(e) => {
            error!("{e:#}");
            std::process::exit(1);
        }
    };

    let (status_tx, status_rx) = mpsc::unbounded_channel::<Status>();
    let (command_tx, command_rx) = mpsc::unbounded_channel::<Command>();

    // Tokio connection manager runs on a background thread
    std::thread::spawn(move || {
        let rt = tokio::runtime::Runtime::new().expect("failed to create tokio runtime");
        rt.block_on(connection_manager(config, key, status_tx, command_rx));
    });

    // Main thread runs the tray icon + Win32 message pump (required on Windows)
    tray::run(status_rx, command_tx);
}

async fn connection_manager(
    config: config::Config,
    key: ssh::SshKey,
    status_tx: mpsc::UnboundedSender<Status>,
    mut command_rx: mpsc::UnboundedReceiver<Command>,
) {
    loop {
        info!(host = %config.server.host, "Connecting...");

        let session = match ssh::SshSession::connect(&config.server, &key).await {
            Ok(s) => s,
            Err(e) => {
                warn!("Connection failed: {e:#}");
                status_tx.send(Status::Error).ok();
                if wait_for_connect_or_quit(&mut command_rx).await == WaitResult::Quit {
                    return;
                }
                continue;
            }
        };

        info!("Connected");
        status_tx.send(Status::Connected).ok();

        let mut handles: Vec<tokio::task::JoinHandle<()>> = config
            .tunnels
            .iter()
            .map(|tc| {
                let session = session.clone();
                let tc = tc.clone();
                tokio::spawn(async move {
                    if let Err(e) = tunnel::run_tunnel(session, tc).await {
                        error!("Tunnel error: {e:#}");
                    }
                })
            })
            .collect();

        let result = monitor(&session, &mut handles, &status_tx, &mut command_rx).await;

        for h in &handles {
            h.abort();
        }
        session.disconnect().await.ok();

        match result {
            MonitorResult::Quit => return,
            MonitorResult::Reconnect => {
                info!("Reconnecting...");
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            MonitorResult::Disconnect => {
                info!("Disconnected by user");
                status_tx.send(Status::Disconnected).ok();
                if wait_for_connect_or_quit(&mut command_rx).await == WaitResult::Quit {
                    return;
                }
            }
        }
    }
}

#[derive(PartialEq)]
enum MonitorResult {
    Reconnect,
    Disconnect,
    Quit,
}

#[derive(PartialEq)]
enum WaitResult {
    Connect,
    Quit,
}

async fn monitor(
    session: &ssh::SshSession,
    handles: &mut Vec<tokio::task::JoinHandle<()>>,
    status_tx: &mpsc::UnboundedSender<Status>,
    command_rx: &mut mpsc::UnboundedReceiver<Command>,
) -> MonitorResult {
    let mut interval = tokio::time::interval(Duration::from_millis(500));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    interval.tick().await; // consume the first immediate tick

    loop {
        tokio::select! {
            cmd = command_rx.recv() => {
                match cmd {
                    Some(Command::Disconnect) => return MonitorResult::Disconnect,
                    Some(Command::Quit) | None => return MonitorResult::Quit,
                    Some(Command::Connect) => {} // ignored while already connected
                }
            }
            _ = interval.tick() => {
                if session.is_closed().await {
                    warn!("SSH session closed unexpectedly");
                    status_tx.send(Status::Error).ok();
                    return match wait_for_connect_or_quit(command_rx).await {
                        WaitResult::Connect => MonitorResult::Reconnect,
                        WaitResult::Quit => MonitorResult::Quit,
                    };
                }
                if handles.iter().any(|h| h.is_finished()) {
                    warn!("A tunnel task exited unexpectedly");
                    status_tx.send(Status::Error).ok();
                    return match wait_for_connect_or_quit(command_rx).await {
                        WaitResult::Connect => MonitorResult::Reconnect,
                        WaitResult::Quit => MonitorResult::Quit,
                    };
                }
            }
        }
    }
}

async fn wait_for_connect_or_quit(
    command_rx: &mut mpsc::UnboundedReceiver<Command>,
) -> WaitResult {
    loop {
        match command_rx.recv().await {
            Some(Command::Connect) => return WaitResult::Connect,
            Some(Command::Quit) | None => return WaitResult::Quit,
            Some(Command::Disconnect) => {} // ignored while not connected
        }
    }
}
