{
  description = "A harness and embeddable core for agents that work toward a goal, within limits, until checks pass";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    home-manager = {
      url = "github:nix-community/home-manager";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      home-manager,
    }:
    let
      inherit (nixpkgs) lib;
      systems = builtins.filter (system: nixpkgs.legacyPackages ? ${system}) [
        "x86_64-linux"
        "aarch64-linux"
        "aarch64-darwin"
      ];
      forAllSystems = f: lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
      release = lib.importJSON ./nix/release.json;
      checks = import ./tools/nix/checks.nix {
        inherit
          self
          nixpkgs
          home-manager
          lib
          systems
          ;
      };
    in
    {
      packages = forAllSystems (
        pkgs:
        let
          system = pkgs.stdenv.hostPlatform.system;
          eukhe-from-source = pkgs.callPackage ./tools/nix/source.nix {
            src = self;
            commit = self.rev or self.dirtyRev or null;
          };
          eukhe-prebuilt = pkgs.callPackage ./tools/nix/package.nix { inherit release; };
        in
        {
          inherit eukhe-from-source;
          default = if release.assets ? ${system} then eukhe-prebuilt else eukhe-from-source;
          eukhe = self.packages.${system}.default;
          bend = pkgs.callPackage ./tools/nix/bend.nix { };
        }
        // lib.optionalAttrs (release.assets ? ${system}) { inherit eukhe-prebuilt; }
      );

      apps = forAllSystems (pkgs: {
        default = {
          type = "app";
          program = lib.getExe self.packages.${pkgs.stdenv.hostPlatform.system}.default;
          meta.description = "Run eukhe";
        };
      });

      devShells = forAllSystems (pkgs: {
        default = pkgs.mkShell {
          inputsFrom = [ self.packages.${pkgs.stdenv.hostPlatform.system}.eukhe-from-source ];
          packages = [
            pkgs.cargo
            pkgs.rustc
            pkgs.clippy
            pkgs.rustfmt
            pkgs.cargo-nextest
            pkgs.cargo-deny
            self.packages.${pkgs.stdenv.hostPlatform.system}.bend
            pkgs.uv
            pkgs.nodejs
            pkgs.git
            pkgs.gitleaks
            pkgs.actionlint
            pkgs.prek
            pkgs.jq
            pkgs.nixfmt
            pkgs.onnxruntime
          ]
          ++ lib.optionals pkgs.stdenv.hostPlatform.isLinux [ pkgs.clang ];
          env.ORT_DYLIB_PATH = "${lib.getLib pkgs.onnxruntime}/lib/libonnxruntime${pkgs.stdenv.hostPlatform.extensions.sharedLibrary}";
        };
      });

      formatter = forAllSystems (pkgs: pkgs.nixfmt);

      checks = forAllSystems (pkgs: checks pkgs);

      overlays.default = final: _prev: {
        eukhe = self.packages.${final.stdenv.hostPlatform.system}.default;
      };

      homeManagerModules.default = import ./tools/nix/home-manager.nix self;
      homeModules.default = self.homeManagerModules.default;
      nixosModules.default = import ./tools/nix/nixos-module.nix self;
    };
}
