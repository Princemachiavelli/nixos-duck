# Step 2: Serve the duck

Caddy is running, but it doesn't know what to serve yet. Caddy is configured
with a *Caddyfile*. On NixOS you don't write that file by hand. Instead you
describe *virtual hosts* in Nix, and NixOS generates the Caddyfile for you.

Replace your `services.caddy.enable = true;` line with:

```nix
services.caddy = {
  enable = true;
  virtualHosts.":80".extraConfig = ''
    root * ${./www}
    file_server
  '';
};
```

What's going on:

- `":80"` means "any hostname, plain HTTP on port 80".
- `${./www}` is a **path** in Nix. When the configuration is built, Nix copies
  your `~/nixos/www` folder into `/nix/store` and puts that store path in
  the Caddyfile. The web server never reads your home directory. It serves
  an immutable copy, and every rebuild with changed files produces a new copy.
- `file_server` tells Caddy to serve the files in `root`.

Rebuild and switch again, then ask the duck to say hello from inside the VM:

```sh
sudo nixos-rebuild switch --flake ~/nixos#machine
curl http://localhost/
curl -s http://localhost/duck.svg | head -n 3
```

✅ This step completes when `http://localhost/` serves the duck page.
