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

  # lessons/<l>/lesson.nix, with defaults filled in.
  # File names (text, solution, home) are strings relative to the lesson dir.
  #   { title; home ? [ ]; steps = [ { title; text; solution ? null;
  #     checks ? (pkgs: [ ]); hostHttp ? [ ]; questions ? [ ]; } ]; }
  loadLesson =
    lesson:
    let
      raw = import "${lessonDir lesson}/lesson.nix";
    in
    raw
    // {
      home = raw.home or [ ];
      steps = map (
        s:
        {
          solution = null;
          checks = _: [ ];
          hostHttp = [ ];
          questions = [ ];
        }
        // s
      ) raw.steps;
    };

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
      meta = loadLesson lesson;
      hasNode = builtins.pathExists "${dir}/node.nix";
    in
    nixpkgs.lib.nixos.evalTest (
      { hostPkgs, ... }:
      let
        toplevelFor =
          file:
          (nixosDemoVM {
            inherit system lesson defaults;
            configuration = file;
          }).config.nodes.machine.system.build.toplevel;

        # Per-step data for the CI script (and the shape the TUI will consume).
        steps = map (s: {
          inherit (s) title hostHttp questions;
          checks = s.checks hostPkgs;
          # Files are named relative to the lesson dir. Interpolating a path
          # value would copy that one file into the store, and then its
          # `./www` would no longer resolve.
          solution = if s.solution == null then null else "${dir}/${s.solution}";
          toplevel = if s.solution == null then null else "${toplevelFor "${dir}/${s.solution}"}";
        }) meta.steps;
        stepToplevels = lib.concatMap (s: lib.optional (s.toplevel != null) s.toplevel) steps;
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
          # needs in the guest's Nix DB: our sources and every step's prebuilt
          # system. Only the VM runner reads this, never the toplevel, so it
          # does not affect the student-side evaluation.
          virtualisation.additionalPaths = [
            self.outPath
            nixpkgs.outPath
          ]
          ++ stepToplevels;
        };

        # Lesson CI: walk the lesson the way a student would. For every step,
        # its checks must FAIL before it and PASS after its solution, and the
        # system the guest builds must equal the host's prediction.
        testScript = ''
          import json, socket, time, urllib.request

          steps = json.loads(${builtins.toJSON (builtins.toJSON steps)})
          home = json.loads(${builtins.toJSON (builtins.toJSON meta.home)})
          REBUILD = "su - student -c 'sudo nixos-rebuild switch --flake /home/student/nixos#machine' 2>&1"

          def switch():
              print(machine.succeed(REBUILD))
              return machine.succeed("readlink -f /run/current-system").strip()

          def guest_ok(cmd):
              status, out = machine.execute(cmd)
              return status == 0

          def host_ok(h):
              url = f"http://127.0.0.1:{h['port']}{h['path']}"
              try:
                  with urllib.request.urlopen(url, timeout=5) as r:
                      return h["contains"] in r.read().decode(errors="replace")
              except Exception as e:
                  print(f"host fetch {url}: {e!r}")
                  return False

          def step_done(s):
              return all(guest_ok(c) for c in s["checks"]) and all(host_ok(h) for h in s["hostHttp"])

          def console_connect():
              c = socket.socket(socket.AF_UNIX)
              c.connect(str(machine.state_dir / "student-console.sock"))
              c.settimeout(0.5)
              return c

          # Like a real terminal (and the TUI), answer cursor-position requests
          # (ESC[6n). systemd's getty sizes serial terminals this way: it parks
          # the cursor at 32766;32766 and expects the clamped position back.
          console_size = [24, 80]

          def console_expect(c, needle, timeout=60, poke=False):
              # poke: press Enter every 2 s. Output produced while nobody was
              # connected is dropped (wait=off), so a fresh prompt must be asked for.
              buf, end, last_poke = b"", time.time() + timeout, 0.0
              while time.time() < end:
                  if poke and time.time() - last_poke > 2:
                      c.sendall(b"\r")
                      last_poke = time.time()
                  try:
                      chunk = c.recv(4096)
                  except socket.timeout:
                      continue
                  for _ in range(chunk.count(b"\x1b[6n")):
                      c.sendall(f"\x1b[{console_size[0]};{console_size[1]}R".encode())
                  buf += chunk
                  if needle.encode() in buf:
                      return buf.decode(errors="replace")
              raise AssertionError(f"console: {needle!r} not seen; got {buf[-500:]!r}")

          machine.start()
          machine.wait_for_unit("multi-user.target")

          with subtest("student console: ttyS1 auto-login, sized by the host"):
              machine.wait_for_unit("serial-getty@ttyS1.service")
              con = console_connect()
              # getty/login flush pending input, so type only once the prompt is up.
              console_expect(con, "student@machine:~]$", poke=True)
              con.sendall(b"echo DUCK-$(whoami)-$TERM\n")
              console_expect(con, "DUCK-student-xterm-256color")
              console_size[:] = [40, 132]
              machine.succeed("stty -F /dev/ttyS1 rows 40 cols 132")
              con.sendall(b"stty size\n")
              console_expect(con, "40 132")
              con.sendall(b"bash -c 'trap \"echo WINCH \\$(stty size)\" WINCH; sleep 4; sleep 1'\n")
              time.sleep(1)
              console_size[:] = [50, 100]
              machine.succeed("stty -F /dev/ttyS1 rows 50 cols 100")
              console_expect(con, "WINCH 50 100")
          booted = machine.succeed("readlink -f /run/current-system").strip()

          with subtest("host populates ~/nixos (as the TUI will)"):
              machine.succeed("install -d -o student -g users /home/student/nixos")
              machine.copy_from_host("${studentFlake hostPkgs lesson}", "/home/student/nixos/flake.nix")
              machine.copy_from_host("${dir}/start.nix", "/home/student/nixos/configuration.nix")
              for f in home:
                  machine.copy_from_host(f"${dir}/{f}", f"/home/student/nixos/{f}")
              machine.succeed("chown -R student:users /home/student/nixos && chmod -R u+w /home/student/nixos")

          with subtest("untouched config rebuilds to the identical node"):
              cur = switch()
              assert cur == booted, f"untouched switch changed the system: {booted} -> {cur}"

          for i, s in enumerate(steps, 1):
              with subtest(f"step {i}: {s['title']}"):
                  if s["checks"] or s["hostHttp"]:
                      assert not step_done(s), f"step {i} checks already pass before the step"
                  if s["solution"]:
                      machine.succeed(f"install -m 0644 -o student -g users {s['solution']} /home/student/nixos/configuration.nix")
                      cur = switch()
                      assert cur == s["toplevel"], f"guest built {cur}, host predicted {s['toplevel']}"
                  assert step_done(s), f"step {i} checks fail after its solution"
                  for q in s["questions"]:
                      answer = machine.succeed(q["answerFrom"]).strip()
                      assert answer, f"no answer for: {q['prompt']}"
                      print(f"Q: {q['prompt']}  A: {answer}")

          with subtest("test plumbing survived the switches"):
              machine.succeed("systemctl is-active backdoor.service")
              machine.succeed("findmnt /nix/.ro-store")
              machine.succeed("ip -4 addr show eth1 | grep -q 192.168.1.")
              machine.succeed("hostname | grep -qx machine")
              con.sendall(b"echo STILL-$(whoami)\n")
              console_expect(con, "STILL-student")
        '';
      }
    );
  # What the TUI needs to run a lesson, as JSON. String context is kept, so
  # the file's closure includes the VM runner (with every step's prebuilt
  # system registered), the lesson files, and the check tools (e.g. curl).
  lessonManifest =
    { system, lesson }:
    let
      pkgs = nixpkgs.legacyPackages.${system};
      dir = lessonDir lesson;
      meta = loadLesson lesson;
      test = nixosDemoVM { inherit system lesson; };
    in
    pkgs.writeText "nixos-duck-${lesson}.json" (
      builtins.toJSON {
        inherit lesson;
        inherit (meta) title;
        vm = "${test.config.nodes.machine.system.build.vm}/bin/run-machine-vm";
        # The node's NICs on test vlans use `-netdev vde,sock=$QEMU_VDE_SOCKET_<n>`;
        # like the test driver, the TUI runs a vde_switch per vlan.
        vlans = test.config.nodes.machine.virtualisation.vlans;
        vdeSwitch = "${pkgs.vde2}/bin/vde_switch";
        studentFlake = "${studentFlake pkgs lesson}";
        start = "${dir}/start.nix";
        home = map (name: {
          inherit name;
          path = "${dir}/${name}";
        }) meta.home;
        steps = map (s: {
          inherit (s) title hostHttp questions;
          text = builtins.readFile "${dir}/${s.text}";
          checks = s.checks pkgs;
        }) meta.steps;
      }
    );
in
{
  inherit nixosDemoVM loadLesson lessonManifest;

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
