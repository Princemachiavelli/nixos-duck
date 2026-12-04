# nixosDemoVM: a nixosTest wrapper for tutorial lessons.
#
# The same function is evaluated in two places:
#   - on the host, to build the VM and the lesson-CI test;
#   - inside the guest, from the student's ~/nixos/flake.nix, with
#     `configuration = ./configuration.nix`.
# Both evaluate the *whole* test from the same store sources (this flake's
# `self` and its pinned nixpkgs). So the system the student switches to is
# the full test node (test instrumentation, qemu-vm, vlan networking,
# `defaults`, lesson plumbing) plus their configuration.nix. An untouched
# configuration rebuilds to the identical toplevel.
{ self, nixpkgs }:
let
  inherit (nixpkgs) lib;

  lessonDir = lesson: "${self}/lessons/${lesson}";

  # The student's flake template; `@lesson@`/`@system@` are filled in per lesson.
  studentFlake =
    pkgs: lesson:
    pkgs.writeText "flake.nix" (
      lib.replaceStrings [ "@lesson@" "@system@" ] [ lesson pkgs.stdenv.hostPlatform.system ] (
        builtins.readFile ./student-flake.nix
      )
    );

  nixosDemoVM =
    {
      system,
      lesson,
      # The student-visible configuration.nix. Defaults to the lesson's start state.
      configuration ? "${lessonDir lesson}/start.nix",
      # Extra node config applied to every node, after the tutorial defaults.
      defaults ? { },
    }:
    let
      dir = lessonDir lesson;
      meta = import "${dir}/lesson.nix";
      hasNode = builtins.pathExists "${dir}/node.nix";
    in
    nixpkgs.lib.nixos.evalTest (
      { config, hostPkgs, ... }:
      let
        solution = nixosDemoVM {
          inherit system lesson defaults;
          configuration = "${dir}/solution.nix";
        };
        solutionToplevel = solution.config.nodes.machine.system.build.toplevel;
        checks = meta.checks hostPkgs;
        rebuild = "su - student -c 'sudo nixos-rebuild switch --flake /home/student/nixos#machine' 2>&1";
      in
      {
        name = "demo-${lesson}";
        hostPkgs = nixpkgs.legacyPackages.${system};

        node.specialArgs = {
          tutorialSrc = self.outPath;
          nixpkgsSrc = nixpkgs.outPath;
        };
        defaults = {
          imports = [
            "${self}/nix/modules/tutorial-vm.nix"
            defaults
          ];
        };

        nodes.machine = {
          imports = [ configuration ] ++ lib.optional hasNode "${dir}/node.nix";
          # Register (not copy: the store is shared) what an offline rebuild
          # needs in the guest's Nix DB. Only the VM runner reads this, never
          # the toplevel, so it does not affect the student-side evaluation.
          virtualisation.additionalPaths = [
            self.outPath
            nixpkgs.outPath
            solutionToplevel
          ];
        };

        # Lesson CI: what the TUI does, scripted.
        testScript = ''
          machine.start()
          machine.wait_for_unit("multi-user.target")
          booted = machine.succeed("readlink -f /run/current-system").strip()

          with subtest("host populates ~/nixos (as the TUI will)"):
              machine.succeed("install -d -o student -g users /home/student/nixos")
              machine.copy_from_host("${studentFlake hostPkgs lesson}", "/home/student/nixos/flake.nix")
              machine.copy_from_host("${dir}/start.nix", "/home/student/nixos/configuration.nix")
              machine.succeed("chown -R student:users /home/student/nixos")

          with subtest("untouched config rebuilds to the identical node"):
              print(machine.succeed("${rebuild}"))
              cur = machine.succeed("readlink -f /run/current-system").strip()
              assert cur == booted, f"untouched switch changed the system: {booted} -> {cur}"

          with subtest("student solution"):
              machine.succeed("install -m 0644 -o student -g users ${dir}/solution.nix /home/student/nixos/configuration.nix")
              print(machine.succeed("${rebuild}"))
              cur = machine.succeed("readlink -f /run/current-system").strip()
              assert cur == "${solutionToplevel}", f"guest built {cur}, host predicted ${solutionToplevel}"
              ${lib.concatMapStringsSep "\n    " (c: "machine.succeed(${builtins.toJSON c})") checks}

          with subtest("test plumbing survived the switch"):
              machine.succeed("systemctl is-active backdoor.service")
              machine.succeed("findmnt /nix/.ro-store")
              machine.succeed("ip -4 addr show eth1 | grep -q 192.168.1.")
              machine.succeed("hostname | grep -qx machine")
        '';
      }
    );
in
{
  inherit nixosDemoVM;

  # For the student's flake: a nixosConfiguration that nixos-rebuild can switch to.
  studentSystem =
    {
      system,
      lesson,
      configuration,
    }:
    {
      config = (nixosDemoVM { inherit system lesson configuration; }).config.nodes.machine;
    };
}
