{
  title = "Serve a page with Apache";
  # Shell commands run as root inside the VM; the step passes when all succeed.
  checks = pkgs: [
    "systemctl is-active httpd.service"
    "${pkgs.curl}/bin/curl -fsS http://localhost/ | grep -q 'hello from apache'"
  ];
}
