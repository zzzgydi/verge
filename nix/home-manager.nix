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
    enable = lib.mkEnableOption ''
      Verge, a desktop proxy client. TUN mode needs the privileged helper that
      `programs.verge.tun` of the NixOS module provides: a user configuration
      cannot install a root service
    '';

    package = lib.mkOption {
      type = lib.types.package;
      default = flake.packages.${pkgs.stdenv.hostPlatform.system}.default;
      defaultText = lib.literalExpression "verge.packages.\${system}.default";
      description = "The Verge package.";
    };

    autoStart = lib.mkEnableOption "starting Verge when a desktop session begins";
  };

  config = lib.mkIf cfg.enable (
    lib.mkMerge [
      {
        assertions = [
          (lib.hm.assertions.assertPlatform "programs.verge" pkgs lib.platforms.linux)
        ];
        home.packages = [ cfg.package ];
      }
      (lib.mkIf cfg.autoStart {
        xdg.configFile."autostart/Verge.desktop" = {
          source = "${cfg.package}/share/applications/com.zzzgydi.verge.desktop";
          # The in-app switch may already have written this file.
          force = true;
        };
      })
    ]
  );
}
