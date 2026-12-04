# Hidden lesson plumbing (not in the student's configuration.nix).
# Forward host 127.0.0.1:8080 to the VM's port 80, so the student can see the
# duck in their own browser, and so the firewall step can be checked from
# outside the VM (loopback inside the VM bypasses the firewall).
{
  virtualisation.forwardPorts = [
    {
      from = "host";
      host.address = "127.0.0.1";
      host.port = 8080;
      guest.port = 80;
    }
  ];
}
