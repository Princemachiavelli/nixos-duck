# Your NixOS configuration. Edit it, then apply it with:
#   sudo nixos-rebuild switch --flake ~/nixos#machine
{ pkgs, ... }:
{
  environment.systemPackages = [ pkgs.htop ];

  services.httpd = {
    enable = true;
    adminAddr = "student@localhost";
    virtualHosts.localhost.documentRoot = pkgs.writeTextDir "index.html" "hello from apache\n";
  };
  networking.firewall.allowedTCPPorts = [ 80 ];
}
