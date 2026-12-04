{
  description = "nix-tutorial: guided tour of NixOS in a TUI-driven QEMU VM";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { self, nixpkgs }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAll = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      packages = forAll (pkgs: {
        default = pkgs.rustPlatform.buildRustPackage {
          pname = "nix-tutorial";
          version = "0.1.0";
          meta.license = pkgs.lib.licenses.bsd3;
          src = pkgs.lib.cleanSource ./.;
          cargoLock.lockFile = ./Cargo.lock;
        };
      });

      # nixosDemoVM / studentSystem. Also consumed *inside* the VM by the
      # student's ~/nixos/flake.nix (via the `tutorial` registry entry).
      lib = import ./nix/lib.nix { inherit self nixpkgs; };

      # One lesson-CI nixosTest per lessons/<name>/.
      checks = forAll (
        pkgs:
        nixpkgs.lib.mapAttrs' (lesson: _: {
          name = "lesson-${lesson}";
          value =
            (self.lib.nixosDemoVM {
              inherit lesson;
              system = pkgs.stdenv.hostPlatform.system;
            }).config.test;
        }) (nixpkgs.lib.filterAttrs (_: t: t == "directory") (builtins.readDir ./lessons))
      );

      devShells = forAll (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [
            cargo
            rustc
            clippy
            rustfmt
            rust-analyzer
            qemu
            nixfmt
          ];
        };
      });

      formatter = forAll (pkgs: pkgs.nixfmt);
    };
}
