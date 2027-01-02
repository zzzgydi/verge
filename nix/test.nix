{
  self,
  home-manager,
  pkgs,
}:

let
  # Takes a TUN lease as the daemon does, then holds it until told to stop.
  leaseClient = pkgs.writers.writePython3 "verge-lease-client" { } ''
    import json
    import pathlib
    import socket
    import time

    helper = socket.socket(socket.AF_UNIX)
    helper.settimeout(30)
    helper.connect("/var/run/verge-helper.sock")
    helper.sendall(b'{"type":"lease_tun","ipv6":false}\n')
    marker, descriptors, _, _ = socket.recv_fds(helper, 1, 1)
    assert marker == b"F" and len(descriptors) == 1, (marker, descriptors)
    replies = helper.makefile("rb")


    def expect_enabled():
        reply = json.loads(replies.readline())
        assert reply["type"] == "tun_enabled", reply


    expect_enabled()
    helper.sendall(b"R")
    expect_enabled()
    pathlib.Path("/tmp/leased").touch()
    while not pathlib.Path("/tmp/release").exists():
        time.sleep(0.2)
  '';

  mihomoConfig = pkgs.writeText "mihomo.yaml" ''
    interface-name: eth1
    tun:
      enable: true
      stack: mixed
      device: utun9
      auto-route: false
    rules:
      - MATCH,DIRECT
  '';
in
pkgs.testers.runNixOSTest {
  name = "verge";

  nodes = {
    server = {
      networking.firewall.allowedTCPPorts = [ 80 ];
      systemd.services.web = {
        wantedBy = [ "multi-user.target" ];
        serviceConfig.ExecStart = "${pkgs.python3}/bin/python3 -m http.server 80 --directory ${pkgs.writeTextDir "index.html" "reached the server"}";
      };
    };

    machine = {
      imports = [
        self.nixosModules.default
        home-manager.nixosModules.home-manager
      ];

      users.users.alice.isNormalUser = true;
      users.users.bob.isNormalUser = true;

      programs.verge = {
        enable = true;
        tun = {
          enable = true;
          user = "alice";
        };
      };
      services.resolved.enable = true;
      environment.systemPackages = [ pkgs.jq ];

      home-manager = {
        useGlobalPkgs = true;
        useUserPackages = true;
        users.bob = {
          imports = [ self.homeModules.default ];
          programs.verge = {
            enable = true;
            autoStart = true;
          };
          home.stateVersion = "26.05";
        };
      };
    };
  };

  testScript =
    { nodes, ... }:
    let
      package = nodes.machine.programs.verge.package;
    in
    ''
      start_all()
      machine.wait_for_unit("multi-user.target")
      server.wait_for_unit("web.service")
      server.wait_for_open_port(80)

      with subtest("the helper socket belongs to the configured user alone"):
          machine.wait_for_unit("verge-helper.service")
          machine.wait_for_file("/run/verge-helper.sock")
          machine.succeed("test \"$(stat -c '%U %a' /run/verge-helper.sock)\" = 'alice 600'")

      with subtest("the daemon starts the bundled core and reaches the helper"):
          machine.succeed(
              "systemd-run --uid=alice --setenv=HOME=/home/alice --unit=verge-daemon "
              "/run/current-system/sw/bin/verge --daemon"
          )
          machine.wait_until_succeeds(
              "su alice -c 'verge cli --json status' "
              "| jq -e '.core_running and .helper.state == \"ready\"'",
              timeout=90,
          )

      with subtest("a config change restarts the core"):
          machine.succeed("su alice -c 'verge cli merge apply \"log-level: debug\"'")
          machine.succeed("su alice -c 'verge cli --json status' | jq -e .core_running")

      with subtest("a TUN lease configures the device and DNS, and cleans up"):
          machine.succeed("systemd-run --uid=alice --unit=verge-lease ${leaseClient}")
          machine.wait_for_file("/tmp/leased", timeout=60)
          machine.succeed("ip link show utun0")
          machine.succeed("resolvectl dns utun0 | grep -F 198.18.0.2")
          machine.succeed("resolvectl domain utun0 | grep -F '~.'")
          machine.succeed("touch /tmp/release")
          machine.wait_until_fails("ip link show utun0", timeout=30)
          machine.fail(
              "su bob -c '${pkgs.python3}/bin/python3 -c \"import socket; "
              "socket.socket(socket.AF_UNIX).connect(\\\"/var/run/verge-helper.sock\\\")\"'"
          )

      with subtest("the firewall lets the mixed TUN stack accept TCP"):
          server_ip = machine.succeed("getent ahostsv4 server | head -n1 | cut -d' ' -f1").strip()
          machine.succeed(
              "systemd-run --unit=mihomo-tun ${package}/lib/verge/sidecar/verge-mihomo "
              "-d /tmp/mihomo -f ${mihomoConfig}"
          )
          machine.wait_until_succeeds("ip -4 addr show utun9 | grep inet", timeout=30)
          machine.succeed(f"ip route add {server_ip}/32 dev utun9")
          machine.succeed(f"ip route get {server_ip} | grep utun9")
          machine.wait_until_succeeds(
              f"curl --fail --max-time 10 http://{server_ip}/ | grep -F 'reached the server'",
              timeout=60,
          )
          machine.succeed("systemctl stop mihomo-tun.service")

      with subtest("Home Manager installs Verge and its login entry"):
          machine.wait_for_unit("home-manager-bob.service")
          machine.succeed("test -x /etc/profiles/per-user/bob/bin/verge")
          machine.succeed("grep -x Exec=verge /home/bob/.config/autostart/Verge.desktop")
    '';
}
