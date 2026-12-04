# Step 3: Look under the hood

`services.caddy` is a NixOS *module*: it turned your few lines into a
systemd unit, a config file in `/etc`, a `caddy` user, and more. Let's go
and look at what it generated.

Show the full unit file, including every drop-in:

```sh
systemctl cat caddy
```

Look for:

- `User=`: which account the server runs as (it isn't root).
- `ExecStart=`: the exact command systemd runs. Note that `caddy` is called
  through a `/nix/store/…` path, and that `--config` points at a file.
- `AmbientCapabilities=`: how a non-root process is allowed to bind port 80.

Now open the config file that `--config` points at:

```sh
cat /etc/caddy/caddy_config
ls -l /etc/caddy/caddy_config       # where does that symlink lead?
```

This is the Caddyfile NixOS generated from your `virtualHosts`. Find the
`root` line: it is the `/nix/store/…-www` copy of your folder.

Answer the questions below in the lesson pane (`Ctrl-]` then `a`). There is
nothing to rebuild in this step.

✅ This step completes when all three answers match what the VM says.
