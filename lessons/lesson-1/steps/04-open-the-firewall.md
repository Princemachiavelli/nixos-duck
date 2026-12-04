# Step 4: Open the firewall

The duck is served inside the VM. This tutorial forwards
**http://localhost:8080** on *your* computer to port 80 of the VM, so try
opening it in your browser.

It hangs. NixOS enables a firewall by default, and every incoming port is
closed until you open it. (`curl http://localhost/` inside the VM worked
because traffic on the loopback interface is always allowed.)

Have a look at the rules NixOS generated:

```sh
sudo iptables -L nixos-fw -n -v   # the chain NixOS's firewall manages
```

Opening a port is one more option. Add it to `configuration.nix`:

```nix
networking.firewall.allowedTCPPorts = [ 80 ];
```

Rebuild and switch:

```sh
sudo nixos-rebuild switch --flake ~/nixos#machine
```

Now reload **http://localhost:8080** in your browser. Quack! 🦆

You've just declared a web server, its content and its firewall rule in one
file. You also saw that NixOS turns that file into systemd units and `/etc`
config, and that `nixos-rebuild switch` applies the changes.

✅ This step completes when the duck is reachable from outside the VM.
