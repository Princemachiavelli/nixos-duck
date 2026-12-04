//! Boot the VM and wire its channels into one event stream.

use crate::manifest::Manifest;
use crate::qmp;
use crate::shell::{self, Shell};
use crate::vm::{self, Dirs};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc::{self, UnboundedSender};

pub enum SessionEvent {
    ShellReady(Shell),
    /// The root shell died (stream broke or a command overran).
    ShellLost(String),
    /// QEMU (the wrapper) exited; includes the log tail.
    VmExited(String),
    ConsoleUp(UnboundedSender<Vec<u8>>),
    Console(Vec<u8>),
    QmpUp(qmp::Qmp),
    QmpEvent(String),
}

/// Launch the VM and start the tasks that feed `tx`.
pub fn start(m: &Manifest, d: &Dirs, tx: UnboundedSender<SessionEvent>) -> anyhow::Result<()> {
    let vm::Launched {
        mut child,
        shell_listener,
        vde,
    } = vm::launch(m, d)?;

    // QEMU exit: report with the log tail (port in use, no KVM, …).
    {
        let tx = tx.clone();
        let log = d.vm_log();
        tokio::spawn(async move {
            let _vde = vde; // keep vde_switch stdin open while the VM runs
            let status = child.wait().await;
            let _ = tx.send(SessionEvent::VmExited(format!(
                "{} — {}",
                status
                    .map(|s| s.to_string())
                    .unwrap_or_else(|e| e.to_string()),
                vm::log_tail(&log, 3).replace('\n', " | ")
            )));
        });
    }

    // Root shell: QEMU connects to our listener; the guest prints a banner
    // once backdoor.service runs.
    {
        let tx = tx.clone();
        let log = d.vm_log();
        tokio::spawn(async move {
            let res = async {
                let (stream, _) =
                    tokio::time::timeout(Duration::from_secs(300), shell_listener.accept())
                        .await??;
                let (mut r, w) = stream.into_split();
                tokio::time::timeout(Duration::from_secs(300), shell::wait_banner(&mut r))
                    .await??;
                anyhow::Ok(shell::spawn(r, w))
            }
            .await;
            match res {
                Ok((shell, died)) => {
                    let _ = tx.send(SessionEvent::ShellReady(shell));
                    let why = died
                        .await
                        .map(|e| format!("{e:#}"))
                        .unwrap_or_else(|e| e.to_string());
                    let _ = tx.send(SessionEvent::ShellLost(why));
                }
                Err(e) => {
                    // Usually QEMU died during startup: say why.
                    tokio::time::sleep(Duration::from_millis(300)).await;
                    let tail = vm::log_tail(&log, 3).replace('\n', " | ");
                    let _ = tx.send(SessionEvent::ShellLost(format!("{e:#} (vm.log: {tail})")));
                }
            }
        });
    }

    // Student console (ttyS1): QEMU listens; connect, pump both ways.
    {
        let tx = tx.clone();
        let path = d.console_socket();
        tokio::spawn(async move {
            let Ok(stream) = qmp::connect_retry(&path, Duration::from_secs(120)).await else {
                return;
            };
            let (mut r, mut w) = stream.into_split();
            let (wtx, mut wrx) = mpsc::unbounded_channel::<Vec<u8>>();
            let _ = tx.send(SessionEvent::ConsoleUp(wtx));
            tokio::spawn(async move {
                while let Some(bytes) = wrx.recv().await {
                    if w.write_all(&bytes).await.is_err() {
                        break;
                    }
                }
            });
            let mut buf = vec![0u8; 8192];
            while let Ok(n) = r.read(&mut buf).await {
                if n == 0 {
                    break;
                }
                let _ = tx.send(SessionEvent::Console(buf[..n].to_vec()));
            }
        });
    }

    // QMP.
    {
        let path = d.qmp_socket();
        tokio::spawn(async move {
            let (etx, mut erx) = mpsc::unbounded_channel();
            if let Ok(q) = qmp::connect(&path, etx).await {
                let _ = tx.send(SessionEvent::QmpUp(q));
                while let Some(ev) = erx.recv().await {
                    let _ = tx.send(SessionEvent::QmpEvent(ev));
                }
            }
        });
    }
    Ok(())
}
