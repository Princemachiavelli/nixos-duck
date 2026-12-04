# Shared NixOS module: imported by the nixosTest node on the host AND by the
# guest's own `nixos-rebuild` (via /etc/nixos-tutorial/entry.nix), so a switch
# from the student's home config keeps the VM plumbing (store overlay,
# backdoor, console) intact. The student never edits this file.
{
  lib,
  pkgs,
  modulesPath,
  ...
}:
let
  # This directory as a content-addressed store path. Evaluating it from the
  # repo or from its own store copy yields the same path, so the host-side
  # node and the guest's own rebuild agree.
  modules = builtins.path {
    path = ./.;
    name = "nixos-tutorial-modules";
  };
  # nixos-rebuild's NIX_PATH entry point: tutorial plumbing + the student's file.
  entry = pkgs.writeText "nixos-tutorial-entry.nix" ''
    {
      imports = [
        ${modules}/tutorial-vm.nix
        /home/student/nixos/configuration.nix
      ];
    }
  '';
in
{
  imports = [
    (modulesPath + "/virtualisation/qemu-vm.nix")
    (modulesPath + "/testing/test-instrumentation.nix")
  ];

  config = {
    # Host /nix/store over 9p + a writable overlay whose upper layer lives on
    # the VM disk (not tmpfs), so rebuild results survive reboots and don't eat RAM.
    virtualisation.mountHostNixStore = true;
    virtualisation.writableStore = true;
    virtualisation.writableStoreUseTmpfs = false;
    virtualisation.memorySize = 4096;
    virtualisation.diskSize = 8192; # sparse qcow2; holds the store overlay upper
    virtualisation.cores = 2;

    # Undo test-instrumentation choices that are hostile to a learner.
    networking.defaultGateway = lib.mkOverride 100 "10.0.2.2";
    networking.nameservers = lib.mkOverride 100 [ "10.0.2.3" ];
    boot.kernel.sysctl."vm.panic_on_oom" = lib.mkForce 0;

    nix.enable = true;
    nix.settings.experimental-features = [
      "nix-command"
      "flakes"
    ];
    nix.nixPath = [
      # toString: reference the (registered) host nixpkgs in place. Interpolating
      # the path would copy all of nixpkgs into the guest store on every eval.
      "nixpkgs=${toString pkgs.path}"
      "nixos-config=${entry}"
    ];
    system.switch.enable = true;
    # Direct kernel boot (qemu-vm.nix default): nothing to install. Without this
    # the guest-side eval defaults to GRUB and `switch` fails installing it.
    boot.loader.grub.enable = false;

    users.users.student = {
      isNormalUser = true;
      extraGroups = [ "wheel" ];
      password = "student";
    };
    security.sudo.wheelNeedsPassword = false;
  };
}
