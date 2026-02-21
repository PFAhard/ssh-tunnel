use anyhow::{Context, Result};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tracing::{info, warn};

use crate::config::TunnelConfig;
use crate::ssh::SshSession;

pub async fn run_tunnel(session: SshSession, config: TunnelConfig) -> Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", config.local_port))
        .await
        .with_context(|| format!("Failed to bind local port {}", config.local_port))?;

    info!(
        "Tunnel open: 127.0.0.1:{} -> {}:{}",
        config.local_port, config.remote_host, config.remote_port
    );

    loop {
        let (stream, peer_addr) = listener.accept().await?;
        info!(%peer_addr, local_port = config.local_port, "Accepted connection");

        let remote_host = config.remote_host.clone();
        let remote_port = config.remote_port;

        let channel = match session
            .open_direct_tcpip(
                &remote_host,
                remote_port,
                &peer_addr.ip().to_string(),
                peer_addr.port(),
            )
            .await
        {
            Ok(ch) => ch,
            Err(e) => {
                warn!(%peer_addr, "Failed to open SSH channel: {e:#}");
                continue;
            }
        };

        tokio::spawn(async move {
            if let Err(e) = handle_connection(stream, channel).await {
                warn!(%peer_addr, "Connection error: {e:#}");
            }
        });
    }
}

async fn handle_connection(
    stream: TcpStream,
    channel: russh::Channel<russh::client::Msg>,
) -> Result<()> {
    stream.set_nodelay(true)?;

    let channel_stream = channel.into_stream();
    let (ch_read, ch_write) = tokio::io::split(channel_stream);
    let (tcp_read, tcp_write) = stream.into_split();

    // Each direction runs as an independent task on separate threads
    let upload = tokio::spawn(copy(tcp_read, ch_write));
    let download = tokio::spawn(copy(ch_read, tcp_write));

    tokio::select! {
        r = upload => r??,
        r = download => r??,
    }

    Ok(())
}

async fn copy<R, W>(mut reader: R, mut writer: W) -> Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = reader.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n]).await?;
    }
    Ok(())
}
