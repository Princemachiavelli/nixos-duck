# nix-tutorial — design

A Rust TUI that gives a guided, challenge-style tour of NixOS. The left pane
holds the lesson text (markdown), hints and progress. The right pane is a live
console into a QEMU NixOS VM. There the student edits
`~/nixos/configuration.nix` and runs
`sudo nixos-rebuild switch --flake ~/nixos#machine`. The TUI
grades progress by running checks inside the VM; it never scrapes the screen.

Tags: **[verified]** means it was demonstrated on 2026-12-03, either by the
lesson-CI tests in this repo (`nix flake check`) or against QEMU 11.1.2 and
nixpkgs `c555305` (pinned in `flake.lock`).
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
| nixosTest | **Build on it:** `nixosDemoVM` wraps it; the student's flake re-evaluates the same test (§1). The Python driver is not used at runtime (§2). |

Retired from the first review: the trust inversion (guest facts are trusted
now), host-injected `fw_cfg` flags, "no 9p shares + bootloader", the custom
guest agent and the `protocol` crate (the test backdoor replaces them), and
the license question.

## 1. `nixosDemoVM`: the nixosTest wrapper

`nix/lib.nix` exports `lib.nixosDemoVM { system, lesson, configuration ? start.nix, defaults ? {} }`,
which returns `nixpkgs.lib.nixos.evalTest` of a test with:

- `defaults` = `nix/modules/tutorial-vm.nix` (our changes to nixosTest's
  default node config) + the caller's `defaults`. It is applied to every node.
- `nodes.machine` = the student's `configuration` + an optional hidden
  `lessons/<l>/node.nix` (lesson plumbing the student shouldn't see).
- `node.specialArgs` = `tutorialSrc` (this flake's `self`) and `nixpkgsSrc`.
- A lesson-CI `testScript` that does what the TUI will do.

Each `lessons/<l>/` becomes `checks.<system>.lesson-<l>`.

### How the student rebuilds without breaking the node

**The guest re-evaluates the whole test.** The host writes `~/nixos/flake.nix`
(from `nix/student-flake.nix`) next to the lesson's `start.nix`:

```nix
inputs.tutorial.url = "tutorial";            # → this flake's source, already in /nix/store
outputs = { tutorial, ... }: {
  nixosConfigurations.machine = tutorial.lib.studentSystem {
    system = "x86_64-linux"; lesson = "apache";
    configuration = ./configuration.nix;     # the only file the student edits
  };
};
```

`studentSystem` is just `{ config = (nixosDemoVM { … }).config.nodes.machine; }`.
`sudo nixos-rebuild switch --flake ~/nixos#machine` therefore builds the full
test node: test instrumentation, qemu-vm, vlan networking, hostname,
`defaults`, lesson `node.nix`, and the student's Apache. It is evaluated from
the same store sources the host used. The student can't drop the VM plumbing
by editing `configuration.nix`, because it isn't in that file.

Verified by `checks.x86_64-linux.lesson-apache`, which runs offline in the
build sandbox [verified 2026-12-03]:

| Step | Result |
|---|---|
| Host-side eval of the student flake vs. the test node | identical `.drv` |
| Untouched `~/nixos` → `nixos-rebuild switch --flake` | `/run/current-system` unchanged (≈13 s) |
| `configuration.nix` with `services.httpd` → switch | toplevel = host prediction; `httpd` active; `curl localhost` OK (≈8 s) |
| After the switch | backdoor active, `/nix/.ro-store` mounted, `eth1` has 192.168.1.x, hostname `machine` |

Making it work offline:

- **Registration.** The node's `virtualisation.additionalPaths = [ self
  nixpkgs solutionToplevel ]` registers these in the guest's Nix DB. Nothing
  is copied, because the store is shared. Only the VM runner reads this list,
  so it doesn't affect the toplevel.
- **Registry.** Flake *inputs* resolve through `nix.settings.flake-registry`
  (the global registry, fetched from GitHub by default), not through
  `/etc/nix/registry.json`. Guest Nix 2.35 failed with "cannot find flake
  'flake:tutorial'". The module therefore points `flake-registry` at a store
  JSON that pins `tutorial` and `nixpkgs` [verified].
- **No copying.** Pass `self.outPath`/`nixpkgs.outPath` (strings with store
  context), never `"${pkgs.path}"` (that copies nixpkgs under a new name,
  which overflowed the disk and changed the toplevel) [verified].
- **Switch support.** `system.switch.enable = true` (nixosTest turns it off)
  and `boot.loader.grub.enable = false` (direct boot; GRUB install failed)
  [verified].
- **Learner-friendly overrides.** Gateway and DNS are restored, and
  `vm.panic_on_oom = 0`. Memory is 4 GiB, and the disk is 8 GiB with the
  overlay upper on it.

### Earlier spike findings (still true)

- The host store comes in over **virtiofs**, with a writable overlay on the
  VM disk.
- After a reboot, `~/nixos` and `/nix/var/nix/profiles/system` persist, but
  direct kernel boot starts the **original** node again (§5).

## 2. Where nixosTest is and isn't used

**Used:** the node definition (`nixosDemoVM`), instrumentation (the root
backdoor on `hvc0` is the probe channel, so there is no custom guest agent),
and lesson CI. Later, multi-node lessons via vlans: the student's rebuild
re-evaluates the whole test, so the other nodes' addresses and `/etc/hosts`
stay consistent.

**Not used:** the Python driver at runtime. The TUI runs the node's VM
(`(nixosDemoVM {…}).config.nodes.machine.system.build.vm`, or the driver's
start script) itself, and speaks the backdoor protocol (`cmd | (base64 -w0;
echo)`, then `echo ${PIPESTATUS[0]}`) directly.

## 3. Lesson format

```
lessons/lesson-1/
  lesson.nix          # title, home files, steps (below)
  start.nix           # copied to ~/nixos/configuration.nix
  solution-1.nix …    # cumulative configuration.nix after each step (CI)
  solution.nix        # final state
  node.nix            # optional hidden plumbing merged into the node (e.g. port forwards)
  www/                # extra files copied into ~/nixos (listed in `home`)
  steps/01-….md       # the walkthrough text the TUI shows
```

```nix
# lesson.nix — file names are strings relative to the lesson dir: interpolating a
# path value copies that single file into the store, breaking its `./www`.
{
  title = "Lesson 1: Host a rubber duck with Caddy";
  home = [ "www" ];
  steps = [
    { title = "Enable Caddy"; text = "steps/01-enable-caddy.md"; solution = "solution-1.nix";
      checks = pkgs: [ "systemctl is-active caddy.service" ]; }               # root shell cmds in the VM
    { title = "Look under the hood"; text = "steps/03-inspect-systemd.md";
      questions = [ { prompt = "Which user does the caddy service run as?";
                      answerFrom = "systemctl show -P User caddy.service"; } ]; } # typed answer == output
    { title = "Open the firewall"; text = "steps/04-open-the-firewall.md"; solution = "solution.nix";
      hostHttp = [ { port = 8080; path = "/duck.svg"; contains = "<svg"; } ]; } # fetched from the host
  ];
}
```

The check kinds:

- **`checks`**: guest commands, run through the root backdoor. All must exit 0.
- **`questions`**: the student types an answer, and it is compared with the
  output of `answerFrom` run in the VM. This suits "go and look" steps such as
  reading `systemctl cat`, without hardcoding volatile values like store paths.
- **`hostHttp`**: an HTTP fetch from the host through a `forwardPorts` entry
  in `node.nix`. Inside the VM, loopback bypasses the firewall, so firewall
  steps can only be checked from outside.

**Lesson CI** (`nix flake check`, one check per lesson directory) walks the
lesson the way a student would:

1. Populate `~/nixos` (flake, `start.nix`, `home` files) and check that an
   untouched switch is a no-op.
2. For each step, its checks must **fail before** it, then its `solution` is
   applied with `nixos-rebuild switch --flake` inside the VM. The resulting
   toplevel must equal the host's prediction, and the checks must **pass**.
   Every answer command must produce output.
3. The VM plumbing (backdoor, store, vlan, hostname) must still be intact.

Every step's toplevel is pre-registered in the guest, so the whole walkthrough
runs offline. `lesson-1` takes about 56 s in the VM [verified 2026-12-03]. The
host fetch timed out before step 4 and succeeded after it.

## 4. Runtime architecture

```
 host: nixos-duck (tokio)                            guest (nixosDemoVM node)
 ┌────────────────────────────┐ student-console.sock ┌─────────────────────────┐
 │ console  bytes ⇄ vt100     ├──── ttyS1 (isa-serial)►│ getty, autologin student│
 │ shell    backdoor protocol ├──── hvc0 (virtconsole)►│ root backdoor shell     │
 │ qmp      quit / events     ├──── qmp                │                         │
 │          serial.log  ◄─────┼──── ttyS0              │ kernel + journal        │
 │ host checks  HTTP/1.0      ├──── hostfwd            │                         │
 │   all ─► mpsc ─► engine::Model::update(Event) ─► Vec<Effect>                │
 └────────────────────────────┘                     └─────────────────────────┘
```

Implemented in `crates/nix-tutorial` (binary `nixos-duck`; one module each:
`manifest`, `vm`, `session`, `shell`, `qmp`, `term`, `keys`, `checks`,
`engine`, `ui`). `nix run .#lesson-1` passes it a manifest from
`lib.lessonManifest` (VM script, student flake, home files, step texts,
checks, questions).

- **Launch** (`vm.rs`) mirrors the test driver without Python. The app runs
  the node's `run-machine-vm` with the driver's QEMU arguments: `-chardev
  socket,id=shell` + `virtconsole` (hvc0; the app *listens*, QEMU connects),
  `-qmp …,server=on,wait=off`, `virtio-rng-pci`, `-serial file:serial.log`,
  `-display none -monitor none -no-reboot`. It also sets the driver's
  environment: `TMPDIR`/cwd = runtime dir, `USE_TMPDIR=1`, `SHARED_DIR`,
  `NIX_DISK_IMAGE`. Each test vlan needs a `vde_switch --hub` with
  `QEMU_VDE_SOCKET_<n>` (the driver's `vlan.py`), or QEMU refuses to start.
  Every process (switches, the run script, virtiofsd, QEMU) shares one
  process group, which is killed on exit and from the panic hook.
  [verified: no leftovers after `q`]
- **Sockets** live in `$XDG_RUNTIME_DIR/nixos-duck/<lesson>/`; disk and logs
  live in `$XDG_STATE_HOME/nixos-duck/<lesson>/` (`vm.log`, `serial.log`).
- **Student console = `ttyS1`**, an `isa-serial` port whose chardev QEMU
  creates (`server=on,wait=off`) via `virtualisation.qemu.options`.
  Virtconsoles and `-serial` don't work here: node options come *before* the
  driver's, so a second virtconsole would become hvc0 and steal the backdoor,
  and a `-serial` would become ttyS0. Autologin getty with
  `TERM=xterm-256color` (template-level env; an instance drop-in shadows the
  template's and breaks agetty). [verified in CI and the TUI]
  - Clients must **answer `ESC[6n`**: systemd/agetty query the cursor
    position, and parking at 32766;32766 garbles the screen otherwise.
    `term.rs` answers from the vt100 cursor at the moment of the query.
  - Clients must **send Enter on connect**: with `wait=off`, output while
    nobody is connected is dropped, so the prompt may already be gone.
- **Resize** goes through the backdoor as `stty -F /dev/ttyS1 rows R cols C`
  (debounced 300 ms), which raises SIGWINCH in the student's foreground job.
  [verified: `stty size` shows the pane's inner size]
- **When checks run.** Only the current step's checks run: on a 5 s timer,
  and 1.5 s after Enter in the console. The backdoor is one serial stream, so
  commands are serialized, each with a guest-side `timeout`. A host-side
  overrun marks the shell dead, because the stream is out of sync.
- **Engine** (`engine.rs`). Pure `Model::update(Event) -> Vec<Effect>`, with
  time passed in via events and unit tests for progression. A step is done
  when its checks pass *and* all its questions are answered. Answers are
  compared with the trimmed output of the question's `answerFrom` command.
- **Keys.** Everything goes to the console except the prefix `Ctrl-]`, which
  gives `a` answer, `n`/`p` step, `j`/`k` scroll text, `q` quit, and
  `Ctrl-]` a literal `Ctrl-]`. Paste is forwarded, bracketed if the guest
  asked for it.
- **`--headless`** boots, waits for shell/QMP/console login, populates
  `~/nixos`, resizes ttyS1, runs step 1's checks, then QMP-quits and checks
  the process group. It's a smoke test that needs no terminal.

### Rust crates

| Concern | Crate |
|---|---|
| UI | `ratatui` 0.30, `crossterm` 0.29 (`event-stream`) |
| Console | `tui-term` 0.3 + `vt100` **0.16** (must match tui-term) [verified] |
| Lesson text | `tui-markdown` 0.3 with `default-features = false` (`highlight-code` pulls in C oniguruma and breaks the plain `buildRustPackage`) [verified] |
| Runtime / wire | `tokio`, `serde_json`, `base64` |
| QMP | in-house, about 150 lines (`qapi` was last released 2024-09) |
| Key encoding | in-house crossterm `KeyEvent` → xterm bytes |

No `portable-pty` (the console is a socket) and no guest-agent crate.

## 5. Lifecycle, reboot, reset

- **Reset** (`Ctrl-]` `r`, not implemented yet): QMP `quit`, delete the
  session disk, and restart. Boot to multi-user takes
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
- **Session disk** at `$XDG_STATE_HOME/nixos-duck/<lesson>/machine.qcow2`.
  For now it is recreated on every launch, so quitting the TUI restarts the
  lesson. Keeping it needs the re-activation fix above.

## 6. Open items

1. ~~Student console and resize~~: done on `ttyS1` (§4).
2. Re-activation on boot (§5).
3. ~~Asserting in CI that the start toplevel is equal~~: done in `nixosDemoVM`'s testScript.
4. Internet inside the VM, exercised outside the sandbox (DNS through slirp
   `10.0.2.3`).
5. A nested-KVM lesson: is `-cpu host` plus `kvm_amd`/`kvm_intel` `nested=1`
   on the host enough?

## 7. Milestones

0. ~~Spike: in-guest rebuild + switch with the host store~~ **done**.
1. ~~`nixosDemoVM` + student flake~~ **done**; ~~student console + resize~~
   **done**. Next: re-activation on boot.
2. ~~TUI: console pane, lesson pane, check runner, questions, QMP quit~~
   **done** (`nix run .#lesson-1`). Remaining: reset, hints, keeping the
   session disk.
3. Lesson loader + check runner over the backdoor + lesson-CI generator.
   Steps and hints in `lesson.nix`.
4. Three or four lessons: packages, a service (nginx), users, generations and
   rollback.
