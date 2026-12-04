# Spike: can a nixosTest node be rebuilt + switched from inside, using a
# config in the student's home, with the host store + on-disk overlay, and
# keep the test backdoor working? Runs offline (sandbox), so the solution's
# toplevel is prebuilt on the host and registered in the guest's Nix DB.
# nixpkgsSrc: the flake input's outPath (a string with store-path context).
# `pkgs.path` would be coerced into a *copy* of nixpkgs, registering the wrong path.
{ nixpkgsSrc }:
{ hostPkgs, ... }:
let
  pkgs = hostPkgs;
  modulesSrc = builtins.path {
    path = ./modules;
    name = "nixos-tutorial-modules";
  };
  # Evaluate exactly what the guest's `nixos-rebuild` will evaluate:
  # <nixpkgs/nixos> with nixos-config = entry.nix = [ tutorial-vm.nix, home config ].
  guestEval =
    configFile:
    import "${nixpkgsSrc}/nixos/lib/eval-config.nix" {
      system = pkgs.stdenv.hostPlatform.system;
      modules = [
        "${modulesSrc}/tutorial-vm.nix"
        configFile
      ];
    };
  solutionToplevel = (guestEval ../lessons/spike/solution.nix).config.system.build.toplevel;
in
{
  name = "spike-rebuild";

  nodes.machine = {
    imports = [
      ./modules/tutorial-vm.nix
      ../lessons/spike/start.nix
    ];
    virtualisation.additionalPaths = [
      solutionToplevel
      nixpkgsSrc
    ];
  };

  testScript = ''
    machine.start()
    machine.wait_for_unit("multi-user.target")

    with subtest("host populates home with the starting config (as the TUI will)"):
        machine.succeed("install -d -o student -g users /home/student/nixos")
        machine.copy_from_host("${../lessons/spike/start.nix}", "/home/student/nixos/configuration.nix")
        machine.succeed("chown student:users /home/student/nixos/configuration.nix")
        machine.fail("command -v hello")

    with subtest("store is host virtiofs + writable overlay on disk"):
        print(machine.succeed("findmnt -n -o SOURCE,FSTYPE,OPTIONS /nix/store /nix/.ro-store /nix/.rw-store || findmnt"))

    with subtest("student edits and switches"):
        machine.succeed("cp ${../lessons/spike/solution.nix} /home/student/nixos/configuration.nix")
        machine.succeed("chown student:users /home/student/nixos/configuration.nix")
        out = machine.succeed("su - student -c 'sudo nixos-rebuild switch' 2>&1")
        print(out)
        machine.succeed("su - student -c hello")
        cur = machine.succeed("readlink -f /run/current-system").strip()
        print("current-system:", cur, "expected:", "${solutionToplevel}")
        assert cur == "${solutionToplevel}", "guest eval differs from host-side guestEval"

    with subtest("backdoor + store survive the switch"):
        machine.succeed("systemctl is-active backdoor.service")
        machine.succeed("findmnt /nix/.ro-store")

    with subtest("what does a reboot boot?"):
        machine.shutdown()
        machine.start()
        machine.wait_for_unit("multi-user.target")
        print("after reboot current-system:", machine.succeed("readlink -f /run/current-system"))
        print("after reboot profile:", machine.succeed("readlink -f /nix/var/nix/profiles/system || true"))
        print("hello after reboot:", machine.execute("su - student -c hello")[0])
        print("home config kept:", machine.succeed("grep -c hello /home/student/nixos/configuration.nix"))
  '';
}
