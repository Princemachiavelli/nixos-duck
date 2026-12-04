{
  title = "Lesson 1: Host a rubber duck with Caddy";

  # Copied into ~/nixos next to configuration.nix.
  home = [ "www" ];

  # Each step: markdown text, and what "done" means.
  #   solution  : the whole configuration.nix after this step (lesson CI only)
  #   checks    : shell commands run as root in the VM; all must succeed
  #   hostHttp  : HTTP fetches from the host via a forwarded port
  #   questions : the student's typed answer is compared with the output of
  #               `answerFrom`, run as root in the VM
  steps = [
    {
      title = "Enable Caddy";
      text = "steps/01-enable-caddy.md";
      solution = "solution-1.nix";
      checks = pkgs: [ "systemctl is-active caddy.service" ];
    }
    {
      title = "Serve the duck";
      text = "steps/02-serve-the-duck.md";
      solution = "solution-2.nix";
      checks = pkgs: [
        "${pkgs.curl}/bin/curl -fsS http://localhost/duck.svg | grep -q '<svg'"
        "${pkgs.curl}/bin/curl -fsS http://localhost/ | grep -q 'Quack'"
      ];
    }
    {
      title = "Look under the hood";
      text = "steps/03-inspect-systemd.md";
      questions = [
        {
          prompt = "Which user does the caddy service run as?";
          answerFrom = "systemctl show -P User caddy.service";
        }
        {
          prompt = "Which file does ExecStart pass to --config?";
          answerFrom = "systemctl cat caddy.service | grep -oE -- '--config [^ ]+' | tail -n1 | cut -d' ' -f2";
        }
        {
          prompt = "From which /nix/store path does Caddy serve your duck?";
          answerFrom = "grep -oE '/nix/store/[a-z0-9]+-www' /etc/caddy/caddy_config | head -n1";
        }
      ];
    }
    {
      title = "Open the firewall";
      text = "steps/04-open-the-firewall.md";
      solution = "solution.nix";
      hostHttp = [
        {
          port = 8080;
          path = "/duck.svg";
          contains = "<svg";
        }
      ];
    }
  ];
}
