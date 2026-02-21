use std::path::{Path, PathBuf};

use anyhow::Context;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct Config {
    pub server: ServerConfig,
    pub tunnels: Vec<TunnelConfig>,
}

#[derive(Debug, Deserialize)]
pub struct ServerConfig {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub private_key: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TunnelConfig {
    pub local_port: u16,
    pub remote_host: String,
    pub remote_port: u16,
}

impl ServerConfig {
    pub fn private_key_path(&self) -> PathBuf {
        expand_tilde(&self.private_key)
    }
}

fn expand_tilde(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/") {
        let home = std::env::var("HOME")
            .or_else(|_| std::env::var("USERPROFILE"))
            .expect("HOME or USERPROFILE environment variable must be set");
        PathBuf::from(home).join(rest)
    } else {
        PathBuf::from(path)
    }
}

pub fn load_config(path: &Path) -> anyhow::Result<Config> {
    let content = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read config file: {}", path.display()))?;
    let config: Config = toml::from_str(&content).context("Failed to parse config file")?;

    anyhow::ensure!(
        !config.tunnels.is_empty(),
        "At least one tunnel must be defined"
    );
    for (i, tunnel) in config.tunnels.iter().enumerate() {
        anyhow::ensure!(
            tunnel.local_port != 0,
            "Tunnel {i}: local_port must be non-zero"
        );
        anyhow::ensure!(
            tunnel.remote_port != 0,
            "Tunnel {i}: remote_port must be non-zero"
        );
        anyhow::ensure!(
            !tunnel.remote_host.is_empty(),
            "Tunnel {i}: remote_host must be non-empty"
        );
    }

    Ok(config)
}
