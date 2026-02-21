# General purpose ssh tunnel

**Disclaimer: This README was written by an AI assistant (Claude). The author has not verified its accuracy — treat it as a starting point and check everything against the actual source code before relying on it.**
---

**P.S. comments in code also written by AI, and optimization part for better bandwidth also tunned by AI, you couldn't trust anyone nowadays**
---

# ssh-tunnel

A Windows system-tray application that keeps one or more SSH local port-forward tunnels alive. When the connection drops it reconnects automatically; the tray icon shows green when connected and red when not.

## Requirements

- Windows (the tray icon and message pump are Windows-specific)
- Rust toolchain (edition 2024, i.e. Rust 1.85 or later)
- An SSH server reachable from your machine
- An SSH private key that the server accepts (tested with Ed25519)

## Building

```
cargo build --release
```

The binary is written to `target/release/ssh-tunnel.exe`.

## Configuration

The application looks for its config file at:

```
%LOCALAPPDATA%\ssh-tunnel\config.toml
```

You can override the path with the `--config` flag (see [Usage](#usage)).

Copy `config.example.toml` as a starting point:

```toml
[server]
host = "example.com"
port = 22
username = "user"
private_key = "~/.ssh/id_ed25519"

[[tunnels]]
local_port = 8080
remote_host = "127.0.0.1"
remote_port = 80

[[tunnels]]
local_port = 5432
remote_host = "127.0.0.1"
remote_port = 5432
```

- `private_key` supports `~/` expansion via `HOME` or `USERPROFILE`.
- Each `[[tunnels]]` entry binds `127.0.0.1:<local_port>` locally and forwards traffic to `<remote_host>:<remote_port>` on the remote side of the SSH connection.
- At least one tunnel must be defined; all ports must be non-zero.

## Usage

Run the binary directly — it has no console window in release builds:

```
ssh-tunnel.exe
```

Optional flag:

```
ssh-tunnel.exe --config C:\path\to\config.toml
```

Once running, a tray icon appears in the Windows system tray:

| Icon | Meaning |
|------|---------|
| Green | Connected and tunnels are active |
| Red | Disconnected or connection error |

Right-clicking (or left-clicking, depending on your system) the icon shows a menu:

- **Connect / Disconnect** — toggle the connection manually
- **Quit** — shut the application down cleanly

## Logging

Logs are written to daily-rotating files under the same app directory as the config:

```
%LOCALAPPDATA%\ssh-tunnel\ssh-tunnel.log.YYYY-MM-DD
```

In debug builds (`cargo run`) logs are also printed to stderr. The default log level is `INFO` for this crate and `WARN` for dependencies. Override with the `RUST_LOG` environment variable:

```
set RUST_LOG=debug
ssh-tunnel.exe
```

## Reconnection behaviour

- If the SSH session closes unexpectedly the icon turns red and the application waits for you to click **Connect**, then reconnects.
- If a tunnel task exits unexpectedly the same wait-and-reconnect flow triggers.
- After a manual disconnect the icon turns red and the application idles until you click **Connect**.
- Keepalives are sent every 15 seconds; after 3 unanswered keepalives (~45 s) the session is considered dead.

## Known limitations

- **No host key verification.** The application currently accepts any server public key. There is a `TODO` in `src/ssh.rs` for implementing `known_hosts` checking. Do not use this over untrusted networks without addressing this.
- Tunnels always bind to `127.0.0.1` only (not exposed on the network interface).
- There is no runtime UI for adding or removing tunnels; a restart is required after editing the config file.
