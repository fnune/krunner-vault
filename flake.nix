{
  description = "krunner-vault: search password managers from KRunner";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      rust-overlay,
    }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAllSystems =
        f:
        nixpkgs.lib.genAttrs systems (
          system:
          f (
            import nixpkgs {
              inherit system;
              overlays = [ rust-overlay.overlays.default ];
            }
          )
        );
    in
    {
      packages = forAllSystems (pkgs: {
        default = pkgs.rustPlatform.buildRustPackage rec {
          pname = "krunner-vault";
          version = (pkgs.lib.importTOML ./Cargo.toml).package.version;
          src = pkgs.lib.cleanSource ./.;
          cargoLock.lockFile = ./Cargo.lock;
          env.KRUNNER_VAULT_CURL = pkgs.lib.getExe pkgs.curl;
          postInstall = ''
            install -D --mode=644 data/krunner-vault.desktop $out/lib/krunner-vault/krunner-vault.desktop
            substituteInPlace $out/lib/krunner-vault/krunner-vault.desktop --replace-fail @version@ ${version}
            install -D --mode=644 data/com.fnune.KRunnerVault.service $out/lib/krunner-vault/com.fnune.KRunnerVault.service
            substituteInPlace $out/lib/krunner-vault/com.fnune.KRunnerVault.service --replace-fail @out@ $out
          '';
          meta = {
            description = "KRunner plugin that searches password managers and copies secrets to the clipboard";
            license = pkgs.lib.licenses.mit;
            mainProgram = "krunner-vault";
            platforms = pkgs.lib.platforms.linux;
          };
        };
      });

      homeManagerModules.default = import ./nix/module.nix self;

      checks = forAllSystems (pkgs: {
        package = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      });

      devShells = forAllSystems (pkgs: {
        default = pkgs.mkShell {
          packages = [
            (pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml)
            pkgs.git-cliff
            pkgs.imagemagick
            pkgs.jq
            pkgs.just
            pkgs.prek
            pkgs.wl-clipboard
          ];
        };
      });
    };
}
