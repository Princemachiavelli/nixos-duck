# Step 1: Enable Caddy

Welcome! In this lesson you'll turn this VM into a web server that hosts a
picture of a rubber duck. Along the way you'll see how NixOS turns a few lines
of configuration into a running, firewalled systemd service.

Everything about this machine is described by one file:

```sh
cat ~/nixos/configuration.nix
ls ~/nixos/www          # the duck picture and a small web page
```

[Caddy](https://caddyserver.com) is a small, modern web server. NixOS
already knows how to run it: you only have to turn it on. Open the file in an
editor (`nano ~/nixos/configuration.nix` or `vim`, whichever you prefer) and
add this line inside the `{ … }`:

```nix
services.caddy.enable = true;
```

Then apply the configuration:

```sh
sudo nixos-rebuild switch --flake ~/nixos#machine
```

`nixos-rebuild` evaluates your configuration, builds the new system, and
*switches* to it: it starts, stops and restarts whatever services changed.
When it finishes, check that Caddy is running:

```sh
systemctl status caddy
```

✅ This step completes when `caddy.service` is active.
