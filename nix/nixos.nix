flake:
{
  config,
  lib,
  pkgs,
  ...
}:

let
  cfg = config.programs.verge;
in
{
  options.programs.verge = {
    enable = lib.mkEnableOption "Verge, a desktop proxy client";

    package = lib.mkOption {
      type = lib.types.package;
      default = flake.packages.${pkgs.stdenv.hostPlatform.system}.default;
      defaultText = lib.literalExpression "verge.packages.\${system}.default";
      description = "The Verge package. The privileged helper comes from it too.";
    };

    autoStart = lib.mkEnableOption "starting Verge when a desktop session begins";

    tun = {
      enable = lib.mkEnableOption "the privileged helper that TUN mode needs";

      user = lib.mkOption {
        type = lib.types.str;
        example = "alice";
        description = "The only user allowed to control the helper.";
      };
    };
  };

  config = lib.mkMerge [
    (lib.mkIf cfg.enable {
      environment.systemPackages = [ cfg.package ];
    })

    (lib.mkIf (cfg.enable && cfg.autoStart) {
      environment.etc."xdg/autostart/Verge.desktop".source =
        "${cfg.package}/share/applications/com.zzzgydi.verge.desktop";
    })

    (lib.mkIf cfg.tun.enable {
      systemd.services.verge-helper = {
        description = "Verge privileged helper";
        wantedBy = [ "multi-user.target" ];
        after = [ "network.target" ];
        path = [
          pkgs.iproute2
          config.systemd.package
        ];
        # The UID is looked up at run time: NixOS users often have none set.
        script = ''
          uid=$(id -u -- ${lib.escapeShellArg cfg.tun.user})
          exec ${cfg.package}/lib/verge/helper/verge-helper --socket /var/run/verge-helper.sock --uid "$uid"
        '';
        serviceConfig = {
          Restart = "on-failure";
          RestartSec = 2;
        };
      };

      networking.firewall = {
        # The default `mixed` stack hands TCP from the TUN device to a local
        # listener, and the firewall would drop those new connections.
        trustedInterfaces = [ (if config.networking.nftables.enable then "utun*" else "utun+") ];
        checkReversePath = lib.mkDefault "loose";
      };
    })
  ];
}
