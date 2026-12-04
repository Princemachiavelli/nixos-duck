# Your NixOS configuration. Edit it, then apply it with:
#   sudo nixos-rebuild switch --flake ~/nixos#machine
{ pkgs, ... }:
{
  environment.systemPackages = [ pkgs.htop ];

  services.caddy = {
    enable = true;
    virtualHosts.":80".extraConfig = ''
      root * ${./www}
      file_server
    '';
  };

  networking.firewall.allowedTCPPorts = [ 80 ];
}
