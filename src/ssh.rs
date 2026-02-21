use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use russh::client;
use russh::keys::load_secret_key;
use russh_keys::key::PrivateKeyWithHashAlg;
use tokio::sync::Mutex;

use crate::config::ServerConfig;

/// A pre-loaded SSH private key. Cheap to clone (the inner key is Arc-wrapped).
#[derive(Clone)]
pub struct SshKey(PrivateKeyWithHashAlg);

impl SshKey {
    pub fn load(path: &std::path::Path) -> Result<Self> {
        let key = load_secret_key(path, None)
            .with_context(|| format!("Failed to load SSH key from {}", path.display()))?;
        Ok(Self(PrivateKeyWithHashAlg::new(Arc::new(key), None)?))
    }
}

struct ClientHandler;

#[async_trait]
impl client::Handler for ClientHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        _server_public_key: &ssh_key::PublicKey,
    ) -> std::result::Result<bool, Self::Error> {
        // Accept all server keys for now.
        // TODO: implement known_hosts checking
        Ok(true)
    }
}

#[derive(Clone)]
pub struct SshSession {
    handle: Arc<Mutex<client::Handle<ClientHandler>>>,
}

impl SshSession {
    pub async fn connect(server: &ServerConfig, key: &SshKey) -> Result<Self> {
        let config = Arc::new(client::Config {
            window_size: 8 * 1024 * 1024,  // 8 MB channel window (vs 2 MB default)
            maximum_packet_size: 32768,     // max allowed by russh without warning
            keepalive_interval: Some(Duration::from_secs(15)),
            keepalive_max: 3,               // disconnect after 3 unanswered keepalives (~45 s)
            ..Default::default()
        });

        let handler = ClientHandler;
        let mut handle =
            russh::client::connect(config, (&*server.host, server.port), handler).await?;

        let auth_res = handle
            .authenticate_publickey(
                &server.username,
                key.0.clone(),
            )
            .await?;

        if !auth_res {
            bail!("SSH authentication failed for user '{}'", server.username);
        }

        Ok(Self {
            handle: Arc::new(Mutex::new(handle)),
        })
    }

    pub async fn open_direct_tcpip(
        &self,
        remote_host: &str,
        remote_port: u16,
        originator_addr: &str,
        originator_port: u16,
    ) -> Result<russh::Channel<client::Msg>> {
        let handle = self.handle.lock().await;
        let channel = handle
            .channel_open_direct_tcpip(
                remote_host,
                remote_port.into(),
                originator_addr,
                originator_port.into(),
            )
            .await?;
        Ok(channel)
    }

    pub async fn is_closed(&self) -> bool {
        self.handle.lock().await.is_closed()
    }

    pub async fn disconnect(&self) -> Result<()> {
        let handle = self.handle.lock().await;
        handle
            .disconnect(russh::Disconnect::ByApplication, "", "en")
            .await?;
        Ok(())
    }
}
