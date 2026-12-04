# nix-tutorial

A CTF-style guided tour of NixOS: a Rust TUI (ratatui) with lesson text on
one side and a live QEMU NixOS VM console on the other. Challenges are graded
by probing the VM's actual state; nothing is scraped from the screen.

Status: **design stage**. See [DESIGN.md](DESIGN.md).

```sh
nix develop          # cargo, rustc, clippy, rust-analyzer, qemu
cargo test --workspace
nix build            # builds the (placeholder) binaries
```

Layout:

- `crates/nix-tutorial`: host TUI
- `crates/guest-agent`: root agent inside the VM; owns the virtio-serial port
- `crates/protocol`: host ↔ agent wire types (NDJSON)
- `lessons/`: lesson data (markdown + checks + NixOS modules)
- `nix/`: NixOS modules (instrumentation, VM base)
