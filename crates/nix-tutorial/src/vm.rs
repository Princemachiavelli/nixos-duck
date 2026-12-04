//! Launch the lesson VM the way the nixosTest driver does, minus Python.
//!
//! The node's `run-machine-vm` script is started with the driver's extra
//! QEMU arguments (root shell on virtconsole hvc0, QMP) and environment
//! (TMPDIR, USE_TMPDIR, SHARED_DIR). The student console (ttyS1) socket is
//! created by QEMU in TMPDIR (see nix/modules/tutorial-vm.nix). The script
//! execs a wrapper that also starts virtiofsd, so the whole process group is
//! killed on exit.

use crate::manifest::Manifest;
use anyhow::Context;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicI32, Ordering};
use tokio::net::UnixListener;
use tokio::process::{Child, Command};

pub struct Dirs {
    /// Sockets and QEMU's TMPDIR (short: unix socket paths are ~108 bytes max).
    pub runtime: PathBuf,
    /// Disk image and logs.
    pub state: PathBuf,
}

impl Dirs {
    pub fn for_lesson(lesson: &str) -> anyhow::Result<Self> {
        let uid = unsafe { libc::getuid() };
        let runtime = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(format!("/tmp/nixos-duck-{uid}")))
            .join("nixos-duck")
            .join(lesson);
        let state = std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
            .context("neither XDG_STATE_HOME nor HOME is set")?
            .join("nixos-duck")
            .join(lesson);
        for d in [&runtime, &state] {
            std::fs::create_dir_all(d).with_context(|| format!("creating {}", d.display()))?;
        }
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o700))?;
        Ok(Dirs { runtime, state })
    }

    pub fn shell_socket(&self) -> PathBuf {
        self.runtime.join("shell")
    }
    pub fn qmp_socket(&self) -> PathBuf {
        self.runtime.join("qmp")
    }
    pub fn console_socket(&self) -> PathBuf {
        self.runtime.join("student-console.sock")
    }
    pub fn vm_log(&self) -> PathBuf {
        self.state.join("vm.log")
    }
    pub fn serial_log(&self) -> PathBuf {
        self.state.join("serial.log")
    }
    pub fn disk(&self) -> PathBuf {
        self.state.join("machine.qcow2")
    }
}

/// Process group of the running VM (0 = none), for cleanup from anywhere,
/// including the panic hook.
static VM_PGID: AtomicI32 = AtomicI32::new(0);

pub struct Launched {
    pub child: Child,
    pub shell_listener: UnixListener,
    /// vde_switch processes; their stdin must stay open (EOF stops them).
    pub vde: Vec<Child>,
}

/// One vde_switch per vlan, as the test driver does (vlan.py). The first
/// process starts the VM's process group; everything else joins it.
/// (switch processes, QEMU_VDE_SOCKET_<n> env, process group).
type VdeStarted = (Vec<Child>, Vec<(String, PathBuf)>, Option<i32>);

fn start_vde(m: &Manifest, d: &Dirs) -> anyhow::Result<VdeStarted> {
    let mut children = Vec::new();
    let mut env = Vec::new();
    let mut pgid = None;
    for nr in &m.vlans {
        let bin = m
            .vde_switch
            .as_ref()
            .context("manifest has vlans but no vdeSwitch")?;
        let ctl = d.runtime.join(format!("vde{nr}.ctl"));
        let _ = std::fs::remove_dir_all(&ctl);
        let mut cmd = Command::new(bin);
        cmd.arg("--sock")
            .arg(&ctl)
            .args(["--dirmode", "0700", "--hub"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(pgid.unwrap_or(0));
        let child = cmd
            .spawn()
            .with_context(|| format!("starting {}", bin.display()))?;
        if pgid.is_none() {
            pgid = child.id().map(|p| p as i32);
            if let Some(p) = pgid {
                VM_PGID.store(p, Ordering::SeqCst);
            }
        }
        // Wait for the control socket before QEMU tries to plug in.
        let sock = ctl.join("ctl");
        for _ in 0..50 {
            if sock.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        anyhow::ensure!(sock.exists(), "vde_switch for vlan {nr} did not start");
        env.push((format!("QEMU_VDE_SOCKET_{nr}"), ctl));
        children.push(child);
    }
    Ok((children, env, pgid))
}

pub fn launch(m: &Manifest, d: &Dirs) -> anyhow::Result<Launched> {
    for p in [d.shell_socket(), d.qmp_socket(), d.console_socket()] {
        let _ = std::fs::remove_file(p);
    }
    // Fresh disk per launch. A kept disk would boot the base system again
    // (direct kernel boot) while ~/nixos says otherwise; see DESIGN.md §5.
    let _ = std::fs::remove_file(d.disk());
    std::fs::create_dir_all(d.runtime.join("shared"))?;

    let (vde, vde_env, pgid) = start_vde(m, d)?;
    let shell_listener = UnixListener::bind(d.shell_socket())?;
    let log = std::fs::File::create(d.vm_log())?;
    let rt = d.runtime.display();
    let child = Command::new(&m.vm)
        .args([
            "-qmp".into(),
            format!("unix:{rt}/qmp,server=on,wait=off"),
            "-chardev".into(),
            format!("socket,id=shell,path={rt}/shell"),
            "-device".into(),
            "virtio-serial".into(),
            "-device".into(),
            "virtconsole,chardev=shell".into(),
            "-device".into(),
            "virtio-rng-pci".into(),
            "-serial".into(),
            format!("file:{}", d.serial_log().display()),
            "-display".into(),
            "none".into(),
            "-monitor".into(),
            "none".into(),
            "-no-reboot".into(),
        ])
        .env("TMPDIR", &d.runtime)
        .env("USE_TMPDIR", "1")
        .env("SHARED_DIR", d.runtime.join("shared"))
        .env("NIX_DISK_IMAGE", d.disk())
        .envs(vde_env)
        .current_dir(&d.runtime)
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .process_group(pgid.unwrap_or(0))
        .spawn()
        .with_context(|| format!("starting {}", m.vm.display()))?;
    if pgid.is_none()
        && let Some(pid) = child.id()
    {
        VM_PGID.store(pid as i32, Ordering::SeqCst);
    }
    Ok(Launched {
        child,
        shell_listener,
        vde,
    })
}

/// Signal the VM's whole process group (QEMU, virtiofsd, wrapper).
pub fn signal_group(sig: libc::c_int) {
    let pgid = VM_PGID.load(Ordering::SeqCst);
    if pgid > 0 {
        unsafe {
            libc::killpg(pgid, sig);
        }
    }
}

/// Is any process of the VM's group still alive?
pub fn group_alive() -> bool {
    let pgid = VM_PGID.load(Ordering::SeqCst);
    pgid > 0 && unsafe { libc::killpg(pgid, 0) } == 0
}

/// TERM the group, wait briefly, then KILL whatever is left.
pub async fn stop_group() {
    signal_group(libc::SIGTERM);
    for _ in 0..30 {
        if !group_alive() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    signal_group(libc::SIGKILL);
}

/// Last `n` lines of a log, for error messages.
pub fn log_tail(path: &Path, n: usize) -> String {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}
