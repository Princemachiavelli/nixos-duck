{
  description = "My NixOS configuration (nix-tutorial)";

  # `tutorial` is this VM's lesson definition, already in /nix/store.
  # It brings the VM plumbing; you only edit ./configuration.nix.
  inputs.tutorial.url = "tutorial";

  outputs =
    { tutorial, ... }:
    {
      # sudo nixos-rebuild switch --flake ~/nixos#machine
      nixosConfigurations.machine = tutorial.lib.studentSystem {
        system = "@system@";
        lesson = "@lesson@";
        configuration = ./configuration.nix;
      };
    };
}
