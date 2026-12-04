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
nix build -L .#checks.x86_64-linux.spike-rebuild    # in-guest rebuild+switch spike (needs KVM)
```

Layout:

- `crates/nix-tutorial`: host TUI
- `nix/modules/tutorial-vm.nix`: NixOS module shared by the VM and the
  guest's own rebuilds (store overlay, backdoor, student user, NIX_PATH)
- `nix/spike-rebuild.nix`: nixosTest proving that an offline in-guest
  `nixos-rebuild switch` works
- `lessons/`: lesson data (`start.nix`, `solution.nix`, steps, checks)

License: BSD-3-Clause.
