//! Minimal QMP client: capabilities handshake, `quit`, and event names.

use anyhow::{Context, bail};
use std::path::Path;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::net::unix::OwnedWriteHalf;
use tokio::sync::mpsc;

pub struct Qmp {
    writer: OwnedWriteHalf,
}

/// Connect (QEMU listens with server=on,wait=off), negotiate, and forward
/// asynchronous event names (SHUTDOWN, RESET, …) to `events`.
pub async fn connect(path: &Path, events: mpsc::UnboundedSender<String>) -> anyhow::Result<Qmp> {
    let stream = connect_retry(path, Duration::from_secs(60)).await?;
    let (reader, mut writer) = stream.into_split();
    let mut lines = BufReader::new(reader).lines();
    let greeting = lines
        .next_line()
        .await?
        .context("QMP closed before greeting")?;
    if !greeting.contains("\"QMP\"") {
        bail!("unexpected QMP greeting: {greeting}");
    }
    writer
        .write_all(b"{\"execute\":\"qmp_capabilities\"}\n")
        .await?;
    tokio::spawn(async move {
        while let Ok(Some(line)) = lines.next_line().await {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&line)
                && let Some(ev) = v.get("event").and_then(|e| e.as_str())
            {
                let _ = events.send(ev.to_string());
            }
        }
    });
    Ok(Qmp { writer })
}

impl Qmp {
    pub async fn quit(&mut self) -> anyhow::Result<()> {
        self.writer.write_all(b"{\"execute\":\"quit\"}\n").await?;
        Ok(())
    }
}

pub async fn connect_retry(path: &Path, within: Duration) -> anyhow::Result<UnixStream> {
    let deadline = tokio::time::Instant::now() + within;
    loop {
        match UnixStream::connect(path).await {
            Ok(s) => return Ok(s),
            Err(e) if tokio::time::Instant::now() >= deadline => {
                return Err(e).with_context(|| format!("connecting to {}", path.display()));
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(200)).await,
        }
    }
}
