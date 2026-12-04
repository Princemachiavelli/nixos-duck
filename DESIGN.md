# nix-tutorial — design

A Rust TUI that gives a guided, challenge-style tour of NixOS. The left pane
holds the lesson text (markdown), hints and progress. The right pane is a live
console into a QEMU NixOS VM. There the student edits
`~/nixos/configuration.nix` and runs `sudo nixos-rebuild switch`. The TUI
grades progress by running checks inside the VM; it never scrapes the screen.

Tags: **[verified]** means it was demonstrated on 2026-12-03, either by the
spike test in this repo (`nix build .#checks.x86_64-linux.spike-rebuild`) or
against QEMU 11.1.2 and nixpkgs `c555305` (pinned in `flake.lock`).
**[spike]** means it is still unproven.

---

## 0. Decisions (2026-12-03)

| Topic | Decision |
|---|---|
| Distribution | `nix run github:…/nix-tutorial`; x86_64-linux host with KVM. |
| Security model | **Learning tool, not a CTF.** The student is root and trusted. No anti-cheat, no host-generated flags, no `fw_cfg` secrets. "Flags" are only a lesson-design device (find a value), and they may live in the store. |
| Network | The VM has internet (slirp). It uses cache.nixos.org for anything off-script. |
| Store | The host `/nix/store` is shared read-only, with a writable overlay whose upper layer is on the VM's disk [verified]. |
| Editing | Inside the guest only. `~/nixos/configuration.nix` is populated from the lesson's starting config [verified]. |
| Console naming | No preference, so the implementation chooses. |
| License | BSD-3-Clause. |
| Nested VMs | If a lesson needs a VM of its own, enable nested KVM (`-cpu host`). |
| nixosTest | **Build on it for lessons, CI and guest instrumentation, but not for the runtime driver** (§2). |

Retired from the first review: the trust inversion (guest facts are trusted
now), host-injected `fw_cfg` flags, "no 9p shares + bootloader", the custom
guest agent and the `protocol` crate (the test backdoor replaces them), and
the license question.

## 1. What the spike proved

`nix/spike-rebuild.nix` is a `nixosTest` that runs in the build sandbox with
no network:

1. It boots a node with `nix/modules/tutorial-vm.nix`. The host store comes
   in over **virtiofs** (the nixpkgs default on Linux, not 9p), and the
   writable overlay sits on the VM disk [verified].
2. The host copies the lesson's `start.nix` into
   `/home/student/nixos/configuration.nix` through the test backdoor, owned
   by `student` [verified].
3. The student writes the solution and runs `sudo nixos-rebuild switch` as
   `student`. It finishes in **≈18 s** with **nothing to build**:
   `/run/current-system` is byte-for-byte the toplevel that the host predicted
   [verified].
4. The backdoor and the store mounts survive the switch [verified].
5. After a reboot, the home config and `/nix/var/nix/profiles/system` (the
   student's generation) persist. But direct kernel boot starts the
   **original** system again, so `hello` is missing [verified]. See §5.

Pitfalls the spike found, now handled in the code:

- `"${pkgs.path}"` copies all of nixpkgs into the store under a new name. In
  the guest that filled the 1 GiB disk (ENOSPC). On the host it produced a
  different toplevel (`0sidbx…` vs `md5if…`). Use `toString pkgs.path` in
  `nix.nixPath`, and use the flake input's `outPath` wherever a store
  reference is needed [verified].
- A guest-side eval defaults to GRUB, so `switch` failed in `grub-install`.
  Set `boot.loader.grub.enable = false` (direct boot) [verified].
- Test nodes set `system.switch.enable` to false. The tutorial module turns it
  back on [verified].
- Test instrumentation sets `networking.defaultGateway`/`nameservers` to null
  and `vm.panic_on_oom = 2`. The tutorial module overrides them so the student
  gets internet, and a rebuild that runs out of memory doesn't panic the VM
  [verified in config; internet not exercised in the sandbox].
- `memorySize` is raised to 4096 MiB (from 1024) and `diskSize` to 8 GiB
  (sparse).

## 2. How nixosTest fits

**Use:**
- **Instrumentation.** `tutorial-vm.nix` imports `qemu-vm.nix` and
  `test-instrumentation.nix`. That gives the root **backdoor shell on
  `hvc0`**, with base64-framed `execute` (`cmd | (base64 -w0; echo)` and
  then `echo ${PIPESTATUS[0]}`). It is our probe channel, and it replaces the
  custom guest agent.
- **Lesson CI.** Each lesson becomes a `runNixOSTest` check exactly like the
  spike. It boots the start state, writes `solution.nix` into home, switches
  offline (the solution's toplevel is pre-registered via `additionalPaths`),
  and runs the lesson's checks with `machine.succeed`. `nix flake check`
  covers every lesson.
- **Multi-machine lessons later.** nixosTest's vlans can come in once
  single-node lessons work.

**Don't use:**
- **The Python test driver at runtime.** Its interactive console
  (`shell_interact`) is deprecated and line-based, and it would put Python in
  the loop. Its job is assertions, not teaching.
- **The test node's toplevel as the student's VM.** The framework adds
  modules (hostname `machine`, a vlan `eth1`, and others) that the student's
  rebuild doesn't include, so the first switch would tear them down. The spike
  saw `stopping network-addresses-eth1` [verified]. Instead, the runtime VM
  is **the same evaluation the guest performs**:

  ```nix
  (import "${nixpkgs}/nixos/lib/eval-config.nix" {
    modules = [ "${tutorialModules}/tutorial-vm.nix" lesson.start ];
  }).config.system.build.vm
  ```

  An untouched home config then rebuilds to a no-op, and only the student's
  edits show up as changes. [spike: assert that the start toplevel is equal
  in a lesson-CI test]

## 3. Lesson format

A lesson is a directory, exposed through the flake as a nixosTest-style module
with extra `tutorial.*` metadata:

```
lessons/03-nginx/
  start.nix        # copied to ~/nixos/configuration.nix
  solution.nix     # CI only (and an optional "show me" escape hatch)
  steps/01.md …    # lesson text + hints
  lesson.nix       # { title, steps = [ { text, hints, checks } ] }
```

A check is a shell command that runs as root through the backdoor, with an
expectation:

```nix
checks = [
  { name = "nginx running";  run = "systemctl is-active nginx"; }
  { name = "serves hello";   run = "curl -fsS localhost | grep -q hello"; }
  { name = "you switched";   run = "test $(readlink /run/current-system) != $(readlink /run/booted-system)"; }
];
```

The same list produces (a) `lesson.json` for the TUI, and (b)
`machine.succeed(run)` lines in the lesson's CI `testScript`. That keeps one
source of truth. Host-side checks (`{ tcp = 8080; }` through `hostfwd`) are
an extra kind.

## 4. Runtime architecture

```
 host: nix-tutorial (tokio)                          guest (eval-config VM)
 ┌────────────────────────────┐  console.sock       ┌─────────────────────────┐
 │ console task  bytes ⇄ vt100├──── hvc1 (virtcon) ─►│ getty, autologin student│
 │ probe task  backdoor proto ├──── hvc0 (virtcon) ─►│ root backdoor shell     │
 │ qmp task   lifecycle/events├──── qmp.sock         │                         │
 │ log pane   serial ttyS0    ├──── serial.sock ────►│ kernel + journal        │
 │ host checks  TCP/HTTP      ├──── hostfwd          │                         │
 │   all ─► mpsc<AppEvent> ─► update() ─► Vec<Effect>                         │
 └────────────────────────────┘                     └─────────────────────────┘
```

- **Sockets.** The app binds them in `$XDG_RUNTIME_DIR/nix-tutorial/<id>/`
  and QEMU connects (`server=off`) [verified on q35]. The nixosTest driver
  itself does the same for its shell and monitor sockets.
- **Launch.** Run the VM's `run-*-vm` script with `QEMU_OPTS` (our chardevs),
  `NIX_DISK_IMAGE` (session disk) and `TMPDIR`. Keep `-nographic` out:
  serial must go to `serial.sock` and the monitor must not be on stdio.
- **Student console = `hvc1`.** A second virtconsole with a getty that
  autologs in `student`. Test instrumentation disables getty on `ttyS0` and
  `hvc0` (they belong to the journal and the backdoor), and `ttyS0` is busy
  with forwarded journal output. [spike]
- **Resize.** The pane size goes through the backdoor as
  `stty -F /dev/hvc1 rows R cols C`, which raises SIGWINCH in the student's
  foreground job. [spike]
- **When checks run.** After each Enter key in the console (debounced by
  about 1 s), after every QMP resume, and on a slow 5 s timer. The backdoor is
  a single serial stream, so probes are queued one at a time, each with a
  timeout. A probe that times out marks the VM "busy", not failed.
- **Engine.** Pure `update(model, event) -> (model, Vec<Effect>)`. Events are
  `Key`, `Resize`, `ConsoleBytes` (drawn only), `ProbeResult`,
  `Vm(VmEvent)`, `QemuExited`, `HostCheck`, and `Tick`. Rendering happens on
  a dirty flag, not once per byte chunk.
- **Focus.** All keys go to the console except the prefix `Ctrl-]`, which
  gives `h` hint, `n`/`p` step, `r` reset menu, and `q` quit.

### Rust crates

| Concern | Crate |
|---|---|
| UI | `ratatui` 0.30, `crossterm` 0.29 (`event-stream`) |
| Console | `tui-term` 0.3 + `vt100` **0.16** (must match tui-term) [verified] |
| Lesson text | `tui-markdown` 0.3 with `default-features = false` (`highlight-code` pulls in C oniguruma and breaks the plain `buildRustPackage`) [verified] |
| Runtime / wire | `tokio`, `tokio-util` `LinesCodec`, `serde_json` |
| QMP | in-house, about 150 lines (`qapi` was last released 2024-09) |
| Key encoding | in-house crossterm `KeyEvent` → xterm bytes |

No `portable-pty` (the console is a socket) and no guest-agent crate.

## 5. Lifecycle, reboot, reset

- **Reset** (`Ctrl-]` `r`): QMP `quit`, delete the session overlay qcow2,
  re-copy `start.nix` on next boot, and restart. Boot to multi-user takes
  about 13 s [verified in spike]. Snapshots aren't used: whether the virtiofs
  store share can be migrated depends on the virtiofsd version [spike, low
  priority].
- **Reboot keeps the student's generation.** This needs fixing: direct boot
  re-runs the base toplevel [verified]. Proposed fix: a tiny early-boot unit
  in `tutorial-vm.nix`. If `/nix/var/nix/profiles/system` differs from
  `/run/current-system`, it runs that profile's
  `bin/switch-to-configuration switch`. Kernel and initrd changes don't take
  effect, and the lesson text says so. Lessons about bootloaders and
  generations use a variant with `virtualisation.useBootLoader = true`
  (systemd-boot and the generations menu) instead. [spike]
- **Session disk** at `$XDG_STATE_HOME/nix-tutorial/<lesson>.qcow2`, so
  progress survives quitting the TUI.

## 6. Open items

1. The `hvc1` student console and resize through the backdoor (§4).
2. Re-activation on boot (§5).
3. Asserting in CI that the start toplevel is equal (§2).
4. Internet inside the VM, exercised outside the sandbox (DNS through slirp
   `10.0.2.3`).
5. A nested-KVM lesson: is `-cpu host` plus `kvm_amd`/`kvm_intel` `nested=1`
   on the host enough?

## 7. Milestones

0. ~~Spike: in-guest rebuild + switch with the host store~~ **done**.
1. Runtime VM from eval-config. `hvc1` console and resize spike. Re-activation
   on boot.
2. TUI: console pane (socket ⇄ vt100, key encoder, prefix), lesson pane, QMP
   lifecycle, reset.
3. Lesson loader + check runner over the backdoor + lesson-CI generator.
   Port the spike to the first real lesson.
4. Three or four lessons: packages, a service (nginx), users, generations and
   rollback.
