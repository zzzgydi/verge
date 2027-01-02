# Verge on NixOS and Home Manager

[简体中文](nixos.zh-CN.md)

The repository is a flake for `x86_64-linux` and `aarch64-linux`. To try Verge without installing it:

```sh
nix run github:zzzgydi/verge
```

There is no binary cache yet, so Nix compiles Verge on your machine.

## Install

Add the input to your flake:

```nix
inputs.verge.url = "github:zzzgydi/verge";
```

### NixOS module

```nix
{
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    verge.url = "github:zzzgydi/verge";
  };

  outputs = { nixpkgs, verge, ... }: {
    nixosConfigurations.my-host = nixpkgs.lib.nixosSystem {
      system = "x86_64-linux";
      modules = [
        ./configuration.nix
        verge.nixosModules.default
        { programs.verge.enable = true; }
      ];
    };
  };
}
```

### Home Manager inside NixOS

```nix
home-manager.users.alice = {
  imports = [ inputs.verge.homeModules.default ];
  programs.verge.enable = true;
};
```

### Standalone Home Manager

```nix
{
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    home-manager = {
      url = "github:nix-community/home-manager";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    verge.url = "github:zzzgydi/verge";
  };

  outputs = { nixpkgs, home-manager, verge, ... }: {
    homeConfigurations.alice = home-manager.lib.homeManagerConfiguration {
      pkgs = nixpkgs.legacyPackages.x86_64-linux;
      modules = [
        ./home.nix
        verge.homeModules.default
        { programs.verge.enable = true; }
      ];
    };
  };
}
```

Both modules accept `programs.verge.autoStart = true` to start Verge with your desktop session. The flake also provides `overlays.default`, which adds `pkgs.verge`.

## TUN mode

TUN mode needs a privileged helper that runs as a root service. Only the NixOS module can provide it:

```nix
programs.verge.tun = {
  enable = true;
  user = "alice"; # the only user allowed to control the helper
};
services.resolved.enable = true; # recommended: routes DNS through the TUN device
```

If Home Manager installs the app, add these options to your NixOS configuration as well. The app cannot install or remove the helper on NixOS.

On other distributions with Nix, install the helper from the app. Install it again if garbage collection removes the store path it was installed from.

## System proxy

Setting the system proxy works on GNOME and KDE only. On niri, Sway, Hyprland and other compositors, use TUN mode.

## Update

Verge does not update itself when Nix installed it. Update the input, then rebuild:

```sh
nix flake update verge
sudo nixos-rebuild switch --flake /etc/nixos   # or: home-manager switch --flake <dir>
```

To update automatically on NixOS:

```nix
system.autoUpgrade = {
  enable = true;
  flake = "/etc/nixos";
  flags = [ "--update-input" "verge" ];
  dates = "daily";
};
```

With standalone Home Manager:

```nix
services.home-manager.autoUpgrade = {
  enable = true;
  useFlake = true;
  flakeDir = "/home/alice/.config/home-manager";
  frequency = "daily";
  preSwitchCommands = [ "nix flake update verge" ];
};
```

The input follows `main`. Once a release that contains the flake is published, you can pin its tag, for example `github:zzzgydi/verge/<tag>`. A pinned tag does not advance by itself.

## Use Mihomo from nixpkgs

Verge ships the Mihomo release it is tested with. To use the one from nixpkgs instead:

```nix
programs.verge.package = inputs.verge.packages.${pkgs.stdenv.hostPlatform.system}.default.override {
  mihomoPackage = pkgs.mihomo;
};
```

The nixpkgs version can be older than the one Verge is tested with.
