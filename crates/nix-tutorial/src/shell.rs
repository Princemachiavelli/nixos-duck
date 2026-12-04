//! Client for the nixosTest root "backdoor" shell on hvc0.
//!
//! Same protocol as the Python test driver (nixos/lib/test-driver):
//! wait for "Spawning backdoor root shell...", then per command send
//! `timeout N bash -c '<cmd>' | (base64 -w 0; echo)`, read one line (stdout,
//! base64), send `echo ${PIPESTATUS[0]}`, read one line (exit status).
//! It is a single serial stream: one command at a time. If a command overruns
//! its host-side deadline the stream is out of sync, so the shell is dead.

use anyhow::{Context, anyhow, bail};
use base64::Engine as _;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot};

pub const BANNER: &[u8] = b"Spawning backdoor root shell...";

#[derive(Debug, Clone)]
pub struct Output {
    pub status: i32,
    pub stdout: String,
}

struct Request {
    cmd: String,
    timeout: Duration,
    reply: oneshot::Sender<anyhow::Result<Output>>,
}

/// Cheap, cloneable handle; requests are serialized by the serving task.
#[derive(Clone)]
pub struct Shell {
    tx: mpsc::Sender<Request>,
}

impl Shell {
    /// Run `cmd` as root in the guest (with `set -euo pipefail`).
    pub async fn run(&self, cmd: impl Into<String>, timeout: Duration) -> anyhow::Result<Output> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(Request {
                cmd: cmd.into(),
                timeout,
                reply,
            })
            .await
            .map_err(|_| anyhow!("root shell is gone"))?;
        rx.await.map_err(|_| anyhow!("root shell is gone"))?
    }
}

/// POSIX single-quote a string.
pub fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

pub fn frame(cmd: &str, timeout: Duration) -> String {
    format!(
        "timeout {} bash -c {} | (base64 -w 0; echo)\n",
        timeout.as_secs().max(1),
        quote(&format!("set -euo pipefail; {cmd}"))
    )
}

/// Read until the guest announces the shell. Per the driver, nothing is
/// printed after the banner, so no buffered bytes are lost here.
pub async fn wait_banner<R: AsyncRead + Unpin>(r: &mut R) -> anyhow::Result<()> {
    let mut seen = Vec::new();
    let mut buf = [0u8; 1024];
    loop {
        let n = r.read(&mut buf).await?;
        if n == 0 {
            bail!("root shell closed before it was ready");
        }
        seen.extend_from_slice(&buf[..n]);
        if seen.windows(BANNER.len()).any(|w| w == BANNER) {
            return Ok(());
        }
    }
}

/// Start serving requests. The join handle resolves with the reason the
/// shell died.
pub fn spawn<R, W>(reader: R, writer: W) -> (Shell, tokio::task::JoinHandle<anyhow::Error>)
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (tx, rx) = mpsc::channel(32);
    (
        Shell { tx },
        tokio::spawn(serve(BufReader::new(reader), writer, rx)),
    )
}

async fn serve<R, W>(
    mut reader: BufReader<R>,
    mut writer: W,
    mut rx: mpsc::Receiver<Request>,
) -> anyhow::Error
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    while let Some(req) = rx.recv().await {
        // Guest-side `timeout` should fire first; this is the backstop.
        let deadline = req.timeout + Duration::from_secs(10);
        match tokio::time::timeout(
            deadline,
            exchange(&mut reader, &mut writer, &req.cmd, req.timeout),
        )
        .await
        {
            Ok(Ok(out)) => {
                let _ = req.reply.send(Ok(out));
            }
            Ok(Err(e)) => {
                let msg = format!("{e:#}");
                let _ = req.reply.send(Err(e));
                return anyhow!("root shell failed: {msg}");
            }
            Err(_) => {
                let _ = req.reply.send(Err(anyhow!("command timed out")));
                return anyhow!("root shell out of sync after a timeout");
            }
        }
    }
    anyhow!("root shell handle dropped")
}

async fn exchange<R, W>(
    reader: &mut BufReader<R>,
    writer: &mut W,
    cmd: &str,
    timeout: Duration,
) -> anyhow::Result<Output>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    writer.write_all(frame(cmd, timeout).as_bytes()).await?;
    writer.flush().await?;
    let mut line = String::new();
    if reader.read_line(&mut line).await? == 0 {
        bail!("root shell closed");
    }
    let stdout = base64::engine::general_purpose::STANDARD
        .decode(line.trim())
        .context("decoding command output")?;

    writer.write_all(b"echo ${PIPESTATUS[0]}\n").await?;
    writer.flush().await?;
    line.clear();
    if reader.read_line(&mut line).await? == 0 {
        bail!("root shell closed");
    }
    let status = line
        .trim()
        .parse()
        .with_context(|| format!("bad exit status {line:?}"))?;
    Ok(Output {
        status,
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    #[test]
    fn quoting_survives_single_quotes() {
        assert_eq!(quote("it's"), r"'it'\''s'");
        assert_eq!(
            frame("echo 'a'", Duration::from_secs(5)),
            "timeout 5 bash -c 'set -euo pipefail; echo '\\''a'\\''' | (base64 -w 0; echo)\n"
        );
    }

    /// A fake guest: answers every framed command with "hi\n" / status 3.
    #[tokio::test]
    async fn round_trip_with_fake_guest() {
        let (host, guest) = tokio::io::duplex(4096);
        let (gr, mut gw) = tokio::io::split(guest);
        tokio::spawn(async move {
            gw.write_all(b"noise\nSpawning backdoor root shell...\n")
                .await
                .unwrap();
            let mut lines = BufReader::new(gr).lines();
            while let Some(l) = lines.next_line().await.unwrap() {
                if l.contains("base64 -w 0") {
                    gw.write_all(b"aGkK\n").await.unwrap(); // "hi\n"
                } else if l.contains("PIPESTATUS") {
                    gw.write_all(b"3\n").await.unwrap();
                }
            }
        });
        let (mut hr, hw) = tokio::io::split(host);
        wait_banner(&mut hr).await.unwrap();
        let (shell, _dead) = spawn(hr, hw);
        let out = shell.run("whatever", Duration::from_secs(5)).await.unwrap();
        assert_eq!(out.stdout, "hi\n");
        assert_eq!(out.status, 3);
        // Serialized: a second request on the same stream also works.
        assert_eq!(
            shell
                .run("again", Duration::from_secs(5))
                .await
                .unwrap()
                .status,
            3
        );
    }
}
