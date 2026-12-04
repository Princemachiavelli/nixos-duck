# Enable Apache

Turn on the Apache HTTP server and give it a page to serve:

```nix
services.httpd = {
  enable = true;
  adminAddr = "student@localhost";
  virtualHosts.localhost.documentRoot = pkgs.writeTextDir "index.html" "hello from apache\n";
};
```

Then `sudo nixos-rebuild switch --flake ~/nixos#machine` and `curl http://localhost/`.

✅ This step completes when `httpd.service` is active and serves the page.
