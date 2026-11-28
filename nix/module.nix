self:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.programs.krunner-vault;
  toml = pkgs.formats.toml { };
  share = "${cfg.package}/lib/krunner-vault";
in
{
  options.programs.krunner-vault = {
    enable = lib.mkEnableOption "krunner-vault, a KRunner plugin that searches password managers";

    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      description = "The krunner-vault package.";
    };

    settings = lib.mkOption {
      type = toml.type;
      default = { };
      description = "Written to `~/.config/krunner-vault/config.toml`. See the README for the keys.";
    };
  };

  config = lib.mkIf cfg.enable {
    home.packages = [ cfg.package ];

    xdg.dataFile."krunner/dbusplugins/krunner-vault.desktop".source = "${share}/krunner-vault.desktop";
    xdg.dataFile."dbus-1/services/com.fnune.KRunnerVault.service".source =
      "${share}/com.fnune.KRunnerVault.service";

    xdg.configFile."krunner-vault/config.toml" = lib.mkIf (cfg.settings != { }) {
      source = toml.generate "krunner-vault.toml" cfg.settings;
    };

    home.activation.restartKrunnerVault = lib.hm.dag.entryAfter [ "linkGeneration" ] ''
      run ${pkgs.procps}/bin/pkill --exact krunner-vault || true
      if [ -n "''${DBUS_SESSION_BUS_ADDRESS:-}" ]; then
        run ${pkgs.dbus}/bin/dbus-send --session --type=method_call --dest=org.freedesktop.DBus \
          /org/freedesktop/DBus org.freedesktop.DBus.ReloadConfig || true
      fi
    '';
  };
}
