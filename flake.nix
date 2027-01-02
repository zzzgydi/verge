{
  description = "Verge, a desktop proxy client built with Rust, GPUI and Mihomo";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    # Provides the toolchain that rust-toolchain.toml names.
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    # Only used by the module test.
    home-manager = {
      url = "github:nix-community/home-manager";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      rust-overlay,
      home-manager,
    }:
    let
      inherit (nixpkgs) lib;
      forAllSystems =
        f:
        lib.genAttrs [ "x86_64-linux" "aarch64-linux" ] (system: f system nixpkgs.legacyPackages.${system});
      toolchainFor =
        pkgs:
        (rust-overlay.lib.mkRustBin { } pkgs.buildPackages).fromRustupToolchainFile ./rust-toolchain.toml;
    in
    {
      packages = forAllSystems (
        _: pkgs:
        let
          toolchain = toolchainFor pkgs;
        in
        rec {
          verge = pkgs.callPackage ./nix/package.nix {
            rustPlatform = pkgs.makeRustPlatform {
              cargo = toolchain;
              rustc = toolchain;
            };
          };
          default = verge;
        }
      );

      # The package that CI checks, not one rebuilt from your nixpkgs.
      overlays.default = final: _: {
        verge = self.packages.${final.stdenv.hostPlatform.system}.default;
      };

      nixosModules.default = import ./nix/nixos.nix self;
      homeModules.default = import ./nix/home-manager.nix self;

      devShells = forAllSystems (
        system: pkgs:
        let
          package = self.packages.${system}.default;
        in
        {
          default = pkgs.mkShell {
            inputsFrom = [ package ];
            packages = [
              ((toolchainFor pkgs).override (previous: {
                extensions = previous.extensions ++ [
                  "clippy"
                  "rust-analyzer"
                  "rust-src"
                  "rustfmt"
                ];
              }))
              pkgs.jq
              pkgs.python3
            ];
            LD_LIBRARY_PATH = lib.makeLibraryPath package.runtimeLibraries;
          };
        }
      );

      checks = forAllSystems (
        system: pkgs:
        {
          package = self.packages.${system}.default;
        }
        // lib.optionalAttrs (system == "x86_64-linux") {
          nixos = import ./nix/test.nix { inherit self home-manager pkgs; };
        }
      );
    };
}
