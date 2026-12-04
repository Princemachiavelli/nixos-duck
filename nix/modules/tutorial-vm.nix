# Tutorial defaults, applied by nixosDemoVM to every node (nixosTest
# `defaults`) on the host AND in the student's in-guest rebuild. These are our
# changes to nixosTest's default node config. The student never edits this.
{
  lib,
  pkgs,
  tutorialSrc,
  nixpkgsSrc,
  ...
}:
let
  pins = {
    tutorial = tutorialSrc;
    nixpkgs = nixpkgsSrc;
  };
in
{
  # Host /nix/store (virtiofs) + a writable overlay whose upper layer lives on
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
  # Pin `tutorial` (this flake's own source) and `nixpkgs` to store paths.
  # Both are string store paths with context, so nothing gets copied.
  # Flake *inputs* are resolved via the global `flake-registry` (fetched from
  # GitHub by default, so it fails offline), not /etc/nix/registry.json, so
  # the pins go there; nix.registry additionally serves `nix shell nixpkgs#…`.
  nix.registry = lib.mapAttrs (_: path: {
    to = {
      type = "path";
      inherit path;
    };
  }) pins;
  nix.settings.flake-registry = pkgs.writeText "flake-registry.json" (
    builtins.toJSON {
      version = 2;
      flakes = lib.mapAttrsToList (id: path: {
        from = {
          type = "indirect";
          inherit id;
        };
        to = {
          type = "path";
          inherit path;
        };
      }) pins;
    }
  );
  nix.nixPath = [ "nixpkgs=${nixpkgsSrc}" ];

  # nixosTest turns switch-to-configuration off; the student needs it.
  system.switch.enable = true;
  # Direct kernel boot: there is no bootloader to install on switch.
  boot.loader.grub.enable = false;

  # The student's console: a second 16550 serial port (ttyS1) with an
  # auto-login getty, on a unix socket the TUI connects to. A fixed ISA index
  # is used because QEMU applies these options *before* the test driver's.
  # A second virtconsole or a plain `-serial` would therefore take hvc0 or
  # ttyS0 from the backdoor or the journal console. The TUI sets the pane size
  # through the backdoor: `stty -F /dev/ttyS1 rows R cols C` (SIGWINCH).
  virtualisation.qemu.options = [
    "-chardev socket,id=duckconsole,path=$TMPDIR/student-console.sock,server=on,wait=off"
    "-device isa-serial,chardev=duckconsole,index=1"
  ];
  services.getty.autologinUser = "student";
  # Pull the instance in without defining it: an instance drop-in would be
  # named overrides.conf too and shadow the template's, which carries NixOS's
  # agetty ExecStart (systemd then falls back to upstream's /usr/bin/agetty).
  systemd.targets.getty.wants = [ "serial-getty@ttyS1.service" ];
  systemd.services."serial-getty@".environment.TERM = "xterm-256color";

  users.users.student = {
    isNormalUser = true;
    extraGroups = [ "wheel" ];
    password = "student";
  };
  security.sudo.wheelNeedsPassword = false;
}
