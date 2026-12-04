{
  description = "nix-tutorial: CTF-style guided tour of NixOS in a TUI-driven QEMU VM";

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

      checks = forAll (pkgs: {
        spike-rebuild = pkgs.testers.runNixOSTest (
          import ./nix/spike-rebuild.nix { nixpkgsSrc = nixpkgs.outPath; }
        );
      });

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
