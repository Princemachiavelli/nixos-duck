# nix-tutorial — design

A Rust TUI that gives a CTF-style guided tour of NixOS. The left pane holds
the lesson text (markdown), hints and a flag prompt. The right pane is a live
console into a QEMU NixOS VM where the student does the work. The TUI grades
progress by asking the VM about its state; it never scrapes the screen.

This document is the **proposed design after review**. The first proposal is
summarised in §0, and each change explains why it was made. Claims are tagged:

- **[verified]**: checked on 2026-12-03 against the QEMU 11.1.2 binary and a
  QEMU 11.1.2 source tree, against `nixos/modules/virtualisation/qemu-vm.nix`
  at the nixpkgs revision pinned in `flake.lock` (`c555305`), or with
  `cargo tree` on this repo's skeleton.
- **[spike]**: plausible, but it needs a booted guest to confirm. Prove it in
  milestone 0 before building on it.

---

## 0. Review summary

| # | First proposal | Verdict | Change |
|---|---|---|---|
| 1 | ratatui + crossterm + tui-term (vt100) for the console | **Keep** | Pin `vt100` to the version `tui-term` uses (0.16 today). Otherwise there are two `Parser` types. [verified] |
| 2 | `portable-pty` to host QEMU's serial console | **Drop** | Use a socket chardev for the serial port and feed its bytes into `vt100`. That needs no PTY, no blocking-reader thread, and it keeps QEMU's stdio mux (Ctrl-A) out of the student's way. |
| 3 | `UnixListener` on `/tmp/ctf-events.sock`, with QEMU started `server=on` | **Fix** | These contradict each other: with `server=on`, QEMU is the listener. Have the **app** listen and QEMU connect (`server=off`), on sockets in a per-session `$XDG_RUNTIME_DIR/nix-tutorial/<id>/` (0700). Fixed `/tmp` paths collide across sessions and can be squatted. Tested on `q35`: QEMU connects to all three sockets at startup, and QMP greeting, `qmp_capabilities`, `query-status` and `quit` all work [verified]. |
| 4 | Shell `PROMPT_COMMAND` writes straight to `/dev/virtio-ports/...` | **Replace** | A guest port is a single-opener char device, and the node is root-owned. Two interactive shells (or a non-root student) would collide or fail [spike]. Use one root-owned **guest agent** that owns the port. Shell hooks talk to the agent over a local unix socket. |
| 5 | `system.activationScripts.ctfProbe` snapshots state on rebuild | **Replace** | Activation scripts run *before* `switch-to-configuration` restarts units, so any unit state they read is stale. They also run at every boot, where a mistake breaks boot. Instead the agent watches `/run/current-system` and sends a *hint*. The host then **pulls** fresh facts. |
| 6 | Guest pushes state, and the host trusts it | **Invert** | The student is root in the guest and can write any JSON. Grading facts come from **host-initiated probes** (request/response) and host-side checks (TCP, QMP). Guest push messages are only "something changed" hints. |
| 7 | `savevm`/`loadvm` for one-key reset | **Change** | Those are HMP commands. QMP has `snapshot-save`/`snapshot-load` (jobs) [verified]. A guest-mounted 9p share adds a migration blocker (`hw/9pfs/9p.c:1591`), and `snapshot-save` refuses while one is present (`migration/savevm.c:3277`) [verified]. The stock `qemu-vm.nix` always mounts `xchg`/`shared` over 9p, and by default the host store too [verified]. Primary reset: **qcow2 overlay chain + restart**. See §5. |
| 8 | `qapi`/`qapi-qmp` crates | **Hand-roll** | Last release 2024-09, and the generated types are huge. We need about 8 commands and 5 events, which is about 150 lines of serde over the same NDJSON codec. Whatever the client, keep QMP types out of `AppEvent` and map them to our own enum. |
| 9 | Channel C: host-side `configuration.nix` over 9p/virtiofs + `notify` | **Defer, optional** | The share blocks snapshots (§5), and editing in the guest is the more authentic lesson. Keep the **TCP/HTTP health check** through `hostfwd`: it is the most honest "is it exposed?" test there is. |
| 10 | `enum CtfState { Task1FixNginx { .. }, .. }` hardcoded | **Data-driven** | Lessons become data (markdown + declarative checks + a NixOS module for the starting state). The engine is a pure `update(state, event) -> (state, Vec<Effect>)`, which is unit-testable and mutation-testable. |
| 11 | `AppEvent` | **Extend** | Add `QemuExited`, `ChannelUp/Down`, `ProbeResult`, `Resize`, and `CheckTimer`. Render on a dirty flag or frame tick, never once per PTY chunk. |
| 12 | Serial console size | **Add** | A serial tty has no SIGWINCH path. The host sends `Resize{rows,cols}` to the agent, which issues `TIOCSWINSZ` on the console tty. That raises SIGWINCH in the student's foreground job. |
| 13 | Flags | **Add** | Anything in the NixOS config lands in the world-readable `/nix/store`, so `grep -r FLAG /nix/store` beats every lesson. Generate flags per session on the host and inject them at runtime (`-fw_cfg name=opt/nixtutorial/flags,file=...`, root-only in guest), or never put them in the guest at all and derive them from host-checked facts (§6). |

Everything else in the first proposal stands: tokio, a single
`mpsc<AppEvent>` funnel, tui-markdown, virtio-serial NDJSON, QMP for lifecycle
events, and the guest's NixOS hooks.

---

## 1. Process & channel topology

```
 host: nix-tutorial (tokio)                                   guest: NixOS
 ┌──────────────────────────────┐   console.sock (serial)   ┌───────────────────────┐
 │ console task ── bytes ──────►├──────────────────────────►│ ttyS0 / hvc0 getty     │
 │   vt100::Parser ◄── bytes ───┤◄──────────────────────────┤  student shell         │
 │                              │   agent.sock (virtio-     │                         │
 │ agent task  ◄─NDJSON────────►├───serial, org.nixtutorial ├► guest-agent (root)     │
 │                              │   .agent)                 │   ▲ /run/nixtutorial.sock│
 │ qmp task    ◄─NDJSON────────►├── qmp.sock                │   │ (bash/zsh hooks)    │
 │ probe task  ── TCP/HTTP ────►├── hostfwd :N → guest :80  │                         │
 │                              │                           │                         │
 │  all ──► mpsc<AppEvent> ──► engine (pure) ──► Vec<Effect> ──► effect runner        │
 └──────────────────────────────┘                           └───────────────────────┘
```

All three unix sockets live in `$XDG_RUNTIME_DIR/nix-tutorial/<session>/`.
The app binds them **before** spawning QEMU, and QEMU connects as a client:

```
-chardev socket,id=con,path=$S/console.sock,server=off
-serial chardev:con
-device virtio-serial
-chardev socket,id=agent,path=$S/agent.sock,server=off
-device virtserialport,chardev=agent,name=org.nixtutorial.agent
-qmp unix:$S/qmp.sock,server=off
```

This removes the connect/retry race: QEMU connects at startup, and fails
fast if the app isn't listening. Tested on `-machine q35`; `-machine none`
has no bus for `virtio-serial` [verified]. If the app dies, QEMU sees a
hangup. While the host side is **disconnected**, QEMU discards guest writes
to a virtserialport (`hw/char/virtio-console.c` `flush_buf`) [verified].
While the host is **connected but not reading**, QEMU throttles the port and
guest writers block. The host must therefore always drain the agent socket.
That is one more reason only the agent, not a shell prompt, should write to
the port.

**Wrapping `qemu-vm.nix`'s runner.** With `virtualisation.graphics = false`
the runner passes `-nographic`, which muxes serial and monitor onto stdio
[verified]. Set `graphics = true` and add `-display none -vga none` through
`QEMU_OPTS`, or set `virtualisation.qemu.consoles` and the options
explicitly, so that the only serial port is our `console.sock` and no
monitor is on stdio. With `useBootLoader = true` the runner's `-append
console=…` does not apply (it is only used for direct boot) [verified].
`console=ttyS0,115200` must therefore go into `boot.kernelParams`, and the
systemd-boot console has to be configured to use serial. Keep the runner's
stdout/stderr as a debug log, not as the console. [spike: confirm the
generated command line with `QEMU_OPTS` appended]

## 2. Rust stack

| Concern | Crate | Notes |
|---|---|---|
| Layout / widgets | `ratatui` 0.30 | single `ratatui-core` across deps [verified] |
| Terminal / input | `crossterm` 0.29 (`event-stream`) | async `EventStream` straight into the funnel |
| Console render | `tui-term` 0.3 + `vt100` 0.16 | vt100 is used only for drawing, never for logic |
| Key → bytes | small in-house encoder | crossterm `KeyEvent` → xterm sequences (arrows, F-keys, Alt-prefix, Ctrl-letters). tui-term does not provide one. |
| Lesson text | `tui-markdown` 0.3 (`default-features = false`) | default `highlight-code` pulls syntect + C oniguruma and breaks the plain `buildRustPackage`; syntect has no bundled Nix grammar anyway. Fall back to plain `Paragraph` for anything it can't render (e.g. tables) |
| Runtime | `tokio` | one task per channel; engine runs on the main task |
| Wire | `serde_json` + `tokio_util::codec::LinesCodec` | shared types in the `protocol` crate |
| QMP | in-house (≈150 LoC) | `qmp_capabilities`, `query-status`, `system_reset`, `quit`, `blockdev-snapshot-sync`, `snapshot-save/load`; events `SHUTDOWN`, `RESET`, `STOP`, `RESUME`, `GUEST_PANICKED` (add `-device pvpanic`) |

**Focus model:** the console pane gets every key except a prefix key (proposed
`Ctrl-]`, as in telnet/virsh console). `Prefix` + key → TUI command: `h` hint,
`f` submit flag, `r` reset menu, `Tab` move focus, `q` quit. Show a hint line
for this permanently.

## 3. Engine

```rust
struct Model { lesson: LessonId, step: usize, facts: Facts, vm: VmPhase, ui: UiState }

enum AppEvent {
    Key(crossterm::event::KeyEvent),
    Resize(u16, u16),
    ConsoleBytes(bytes::Bytes),          // drawn only; never read by the engine
    Agent(protocol::Message),            // hints + probe results
    AgentLink(LinkState),                // Up / Down
    Vm(VmEvent),                         // our own enum, mapped from QMP
    QemuExited(std::process::ExitStatus),
    HostProbe(HostProbeResult),          // TCP/HTTP checks
    Tick,
}

enum Effect {
    Probe(Vec<protocol::FactQuery>),     // → agent
    HostProbe(HostProbeSpec),            // → TCP/HTTP
    Vm(VmCommand),                       // → QMP or process control
    Console(Vec<u8>),                    // → serial socket
    Render,
}

fn update(m: Model, ev: AppEvent) -> (Model, Vec<Effect>);   // pure, no I/O
```

A step is complete when all of its **checks** hold over `Facts`. Checks are
declarative and come from the lesson file:

```toml
# lessons/03-nginx/lesson.toml
title = "Serve a page"
module = "./start.nix"        # NixOS module defining the broken starting state

[[step]]
text  = "01-fix.md"
hints = ["hint1.md", "hint2.md"]
checks = [
  { unit_active = "nginx.service" },
  { http = { guest_port = 80, path = "/", body_contains = "hello" } },
  { system_changed = true },   # /run/current-system differs from boot
]

[[step]]
text = "02-flag.md"
checks = [{ flag = "nginx-root" }]   # host-generated, see §6
```

Lesson CI: every lesson ships a `solution.nix`. A `nixosTest` boots the start
state, applies the solution, and asserts that the engine's checks pass. This
gives one test per lesson in `nix flake check`.

## 4. Guest agent

`crates/guest-agent`, packaged by this flake and enabled by
`nixosModules.instrumentation`. It runs as a root systemd service with
`Restart=always`.

- It is the **only** opener of `/dev/virtio-ports/org.nixtutorial.agent`.
- It answers `Probe` requests (`systemctl is-active`, `readlink
  /run/current-system`, file hashes, …). The answer set is fixed by
  `FactQuery`; there is no arbitrary exec.
- It applies `Resize` with `TIOCSWINSZ` on the console tty.
- It listens on `/run/nixtutorial.sock` (mode 0666). Bash `PROMPT_COMMAND` and
  zsh `precmd` (from `environment.interactiveShellInit`) send
  `{exit, pwd, cmd}` there with a short timeout. If the agent is gone, the
  prompt never stalls.
- It inotify-watches `/run/current-system` and sends a `Changed` hint, so the
  host re-probes after every `nixos-rebuild switch`. This is not a grading
  fact.

**Considered: qemu-guest-agent (`guest-exec`).** It already exists and is
packaged in nixpkgs. The downsides: arbitrary exec is a larger surface, it
offers no push hints, no resize, and no shell-hook relay. It is still useful
as a fallback. Enabling `services.qemuGuest` on a second port costs nothing.

**Keeping the student out of it:** the tutorial's flake *imports* the
student's `configuration.nix`, not the other way round. The VM's
`nixos-rebuild` uses `/etc/nixos/flake.nix`, which we generate. That flake
pins nixpkgs to the host's and includes `instrumentation` along with the
student's file. If the student deletes their imports, the agent survives. If
they deliberately break the generated flake, a check notices that the agent
link went down ("you removed the tutorial's instrumentation — prefix-r to
restore").

## 5. VM lifecycle & reset

Build the VM from nixpkgs' `qemu-vm.nix` (`config.system.build.vm`). The
app runs the generated `run-*-vm` script with `QEMU_OPTS` (our sockets) and
`NIX_DISK_IMAGE` (session disk). We do not hand-roll a QEMU command line.

- `virtualisation.useBootLoader = true`. This gives a real systemd-boot
  generation menu, so "boot the previous generation" can itself be a lesson.
  It also turns off `mountHostNixStore` by default [verified].
- Force `virtualisation.sharedDirectories = lib.mkForce { }` so that no 9p
  shares are mounted (`xchg`/`shared` are on by default) [verified].
- Disks: `base.qcow2` (read-only, built once per lesson set) → `checkpoint-N.qcow2`
  → `session.qcow2`.
  - **Checkpoint** (lesson start, or the student asks): QMP
    `blockdev-snapshot-sync` creates a new overlay live. That is disk-only and
    does not involve migration.
  - **Reset to checkpoint**: `quit`, delete `session.qcow2`, create a fresh
    overlay on the checkpoint, and restart. A cold boot is a few seconds with
    KVM [spike: measure].
  - **Hard reset**: the same, but from `base.qcow2`.
- Optional fast path: once there are no 9p mounts, try QMP
  `snapshot-save`/`snapshot-load` for instant resets [spike]. Keep the overlay
  path as the fallback.
- `GUEST_PANICKED` or an unexpected `SHUTDOWN` → show the reset menu.
- No `/dev/kvm` → fall back to TCG with a visible warning.

**Rebuilds inside the guest: the biggest unknown.** With
`useBootLoader = true` and no host store share, everything `nixos-rebuild`
needs must already be in the guest's disk image:

- the nixpkgs *source* (evaluation reads it): pin it with `nix.registry`
  and `nix.nixPath` to the host's input, and include it in
  `virtualisation.additionalPaths`;
- the inputs of the generated `/etc/nixos/flake.nix`;
- each lesson's `solution.nix` toplevel, so that expected answers only
  relink;
- the build-time closure of anything evaluated but not prebuilt (for
  example the `etc`, `system-path` and unit derivations; these are cheap
  builds, but their builders must be present).

Evaluating a full NixOS system needs roughly 1–2 GiB of RAM, and
`virtualisation.memorySize` defaults to 1024 MiB [verified], so plan for
3–4 GiB. Keep slirp networking with cache.nixos.org as the substituter for
off-script answers. [spike: does an offline `nixos-rebuild switch` succeed
in the guest, how large is the image, and how long does it take?] Open
question: see §7.

## 6. Flags

Flags exist so that a lesson can say "go find it" (`journalctl`, `nix-store
-q --references`, …). They must not be greppable from the store:

- The host generates `flag_<id> = hex(random 16B)` per session.
- They are injected with `-fw_cfg name=opt/nixtutorial/<id>,file=...`. The guest
  reads them from `/sys/firmware/qemu_fw_cfg/by_name/opt/nixtutorial/<id>/raw`
  (root-only; `qemu_fw_cfg` module) and places them where the lesson wants
  (a unit's environment, a log line, a file with given perms).
- Grading compares against the host's copy. The guest never learns which
  submissions are right.

This is a tutorial, not a competition. The aim is to make sure the *lesson*
can't be skipped by accident, not to be tamper-proof against a root user who
is trying to cheat.

## 7. Open questions (need a decision)

1. **Host requirements.** Is a NixOS (or at least Nix) host on x86_64 Linux
   with KVM acceptable, distributed as `nix run github:…/nix-tutorial`? An
   aarch64 or macOS host changes the QEMU and accelerator story.
2. **Rebuild network.** Should rebuilds work fully offline (bigger image,
   only scripted answers work) or allow network (small image, needs internet)?
   Proposal: allow network, and pre-seed the expected answers.
3. **Where the student edits.** Inside the guest only (proposed), or also
   host-side files over a share? The share costs us snapshots (§5).
4. **Console transport.** Serial `ttyS0` (proposed, and it also shows boot and
   systemd-boot) or `hvc0` (virtio-console; faster, but it misses the
   firmware/bootloader output)?
5. **License.** The workspace has no license declared yet. Choose one
   (for example MIT OR Apache-2.0) before publishing.

## 8. Milestones

0. **Spike** (resolve every [spike] tag) using a `qemu-vm.nix` VM with the
   sockets above (app-listens/QEMU-connects is already verified):
   - the generated runner command line with `QEMU_OPTS`, serial-only console
     including systemd-boot;
   - single-opener port behaviour;
   - `TIOCSWINSZ` → SIGWINCH on ttyS0;
   - **offline `nixos-rebuild switch` in the guest**: store contents, image
     size, RAM and time;
   - `blockdev-snapshot-sync` + overlay restart time;
   - whether `snapshot-save` works with no 9p mounts.
1. Console pane: serial ↔ vt100, key encoder, prefix key, resize.
2. QMP client + lifecycle + reset menu.
3. Guest agent + `instrumentation` module + probe round-trip.
4. Engine + lesson loader + 2 lessons + `nixosTest` lesson CI.
5. Flags via fw_cfg, then the lesson-authoring guide.
