# 在 NixOS 与 Home Manager 上使用 Verge

[English](nixos.md)

本仓库是一个 flake，支持 `x86_64-linux` 和 `aarch64-linux`。不安装、直接试用：

```sh
nix run github:zzzgydi/verge
```

目前没有二进制缓存，Nix 会在你的电脑上编译 Verge。

## 安装

在你的 flake 中添加输入：

```nix
inputs.verge.url = "github:zzzgydi/verge";
```

### NixOS 模块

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

### NixOS 内的 Home Manager

```nix
home-manager.users.alice = {
  imports = [ inputs.verge.homeModules.default ];
  programs.verge.enable = true;
};
```

### 独立 Home Manager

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

两个模块都支持 `programs.verge.autoStart = true`，让 Verge 随桌面会话启动。flake 还提供 `overlays.default`，用于添加 `pkgs.verge`。

## TUN 模式

TUN 模式需要一个以 root 服务运行的特权 Helper，只有 NixOS 模块能提供：

```nix
programs.verge.tun = {
  enable = true;
  user = "alice"; # 唯一允许控制 Helper 的用户
};
services.resolved.enable = true; # 推荐：让 DNS 经过 TUN 设备
```

如果应用由 Home Manager 安装，也需要在 NixOS 配置中加入这些选项。在 NixOS 上，应用内无法安装或卸载 Helper。

在装有 Nix 的其他发行版上，请在应用内安装 Helper。如果垃圾回收删除了安装时使用的 store 路径，需要重新安装。

## 系统代理

系统代理仅支持 GNOME 和 KDE。niri、Sway、Hyprland 等合成器请使用 TUN 模式。

## 更新

由 Nix 安装的 Verge 不会自我更新。请更新输入后重建：

```sh
nix flake update verge
sudo nixos-rebuild switch --flake /etc/nixos   # 或：home-manager switch --flake <目录>
```

在 NixOS 上自动更新：

```nix
system.autoUpgrade = {
  enable = true;
  flake = "/etc/nixos";
  flags = [ "--update-input" "verge" ];
  dates = "daily";
};
```

独立 Home Manager：

```nix
services.home-manager.autoUpgrade = {
  enable = true;
  useFlake = true;
  flakeDir = "/home/alice/.config/home-manager";
  frequency = "daily";
  preSwitchCommands = [ "nix flake update verge" ];
};
```

该输入默认跟随 `main`。首个包含 flake 的版本发布后，可以用标签固定版本，例如 `github:zzzgydi/verge/<标签>`。固定的标签不会自动前进。

## 使用 nixpkgs 中的 Mihomo

Verge 默认附带经过测试的 Mihomo 版本。如需改用 nixpkgs 中的版本：

```nix
programs.verge.package = inputs.verge.packages.${pkgs.stdenv.hostPlatform.system}.default.override {
  mihomoPackage = pkgs.mihomo;
};
```

nixpkgs 中的版本可能落后于 Verge 测试过的版本。
