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
      lessonDirs = nixpkgs.lib.filterAttrs (_: t: t == "directory") (builtins.readDir ./lessons);
      forAll = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      packages = forAll (
        pkgs:
        let
          system = pkgs.stdenv.hostPlatform.system;
          nixos-duck = pkgs.rustPlatform.buildRustPackage {
            pname = "nixos-duck";
            version = "0.1.0";
            meta.license = pkgs.lib.licenses.bsd3;
            meta.mainProgram = "nixos-duck";
            # Only the Rust sources: editing a lesson must not rebuild the TUI.
            src = pkgs.lib.fileset.toSource {
              root = ./.;
              fileset = pkgs.lib.fileset.unions [
                ./Cargo.toml
                ./Cargo.lock
                ./crates
              ];
            };
            cargoLock.lockFile = ./Cargo.lock;
          };
          # `nix run .#<lesson>`: the TUI with that lesson's manifest.
          lessonApps = nixpkgs.lib.mapAttrs (
            lesson: _:
            pkgs.writeShellScriptBin "nixos-duck-${lesson}" ''
              exec ${nixpkgs.lib.getExe nixos-duck} --lesson ${
                self.lib.lessonManifest { inherit system lesson; }
              } "$@"
            ''
          ) lessonDirs;
        in
        lessonApps
        // {
          inherit nixos-duck;
          default = lessonApps.lesson-1;
        }
      );

      # nixosDemoVM / studentSystem. Also consumed *inside* the VM by the
      # student's ~/nixos/flake.nix (via the `tutorial` registry entry).
      lib = import ./nix/lib.nix { inherit self nixpkgs; };

      # One lesson-CI nixosTest per lessons/<name>/.
      checks = forAll (
        pkgs:
        nixpkgs.lib.mapAttrs' (lesson: _: {
          name = lesson;
          value =
            (self.lib.nixosDemoVM {
              inherit lesson;
              system = pkgs.stdenv.hostPlatform.system;
            }).config.test;
        }) lessonDirs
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
