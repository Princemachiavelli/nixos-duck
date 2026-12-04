# nix-tutorial

A guided, challenge-style tour of NixOS: a Rust TUI (ratatui) with lesson
text on one side and a live QEMU NixOS VM console on the other. The student
edits `~/nixos/configuration.nix` inside the VM and runs `nixos-rebuild
switch`. Progress is graded by running checks in the VM; nothing is scraped
from the screen.

Status: **design + spike**. See [DESIGN.md](DESIGN.md).

```sh
nix develop                                         # cargo, rustc, clippy, rust-analyzer, qemu
cargo test --workspace
nix build                                           # placeholder TUI binary
nix build -L .#checks.x86_64-linux.lesson-1         # lesson CI: walk lesson 1 in a VM (needs KVM)
nix flake check                                     # every lesson
```

Layout:

- `crates/nix-tutorial`: host TUI
- `nix/lib.nix`: `nixosDemoVM` (nixosTest wrapper) and `studentSystem`
  (used by the student's flake inside the VM)
- `nix/modules/tutorial-vm.nix`: our node defaults (store overlay, registry
  pins, switch support, student user)
- `nix/student-flake.nix`: template for `~/nixos/flake.nix` in the guest
- `lessons/`: lesson data (`lesson.nix`, `start.nix`, per-step solutions, step
  texts, extra home files)
  - `lesson-1`: host a rubber duck with Caddy: enable a service, serve files
    from the store, inspect the systemd unit, open the firewall
  - `apache`: minimal single-step example

License: BSD-3-Clause.
