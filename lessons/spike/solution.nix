{ pkgs, ... }:
{
  environment.systemPackages = [
    pkgs.htop
    pkgs.hello
  ];
}
