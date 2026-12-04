# Your NixOS configuration. Edit it, then apply it with:
#   sudo nixos-rebuild switch --flake ~/nixos#machine
{ pkgs, ... }:
{
  environment.systemPackages = [ pkgs.htop ];

  services.caddy.enable = true;
}
