{
  title = "Serve a page with Apache";
  steps = [
    {
      title = "Enable Apache";
      text = "steps/01-enable-apache.md";
      solution = "solution.nix";
      checks = pkgs: [
        "systemctl is-active httpd.service"
        "${pkgs.curl}/bin/curl -fsS http://localhost/ | grep -q 'hello from apache'"
      ];
    }
  ];
}
