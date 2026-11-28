# krunner-vault

A KRunner plugin that searches your password managers and copies a secret to the clipboard. It runs as a D-Bus runner on KDE Plasma 6 under Wayland. The first supported password manager is [rbw](https://github.com/doy/rbw), an unofficial Bitwarden client.

![Searching for "git" shows GitHub, GitLab and a self-hosted Git server, and buttons to open the item, copy the username, copy the password and copy the one-time code](docs/screenshots/search.png)

## What it does

- Type `bw github` in KRunner, or open KRunner showing only this plugin with `krunner-vault show` and type `github`.
- Enter copies the password of a login. The buttons on a result open the item in the Bitwarden web vault, copy the username, copy the password, and copy the one-time code when the item has one. Enter on a secure note, card or identity opens it in the web vault.
- KRunner shows a result's buttons when the result is selected. Tab moves through them and Enter runs the highlighted one; Shift+Enter runs the first, "Open in vault".

    ![Searching for "mail" shows Proton Mail with a button for its one-time code, and Fastmail](docs/screenshots/one-time-code.png)

- Copied passwords and codes carry KDE's password hint, so Klipper keeps them out of its history. They are cleared from the clipboard half a second after the first paste, or after 30 seconds.

    ![After copying GitHub's username and then its password, Klipper keeps only the username and says the clipboard holds sensitive data](docs/screenshots/clipboard.png)

- After you unlock once in a session, items stay searchable when the vault locks again. Picking one asks for your master password through rbw's pinentry.

    ![A search while the vault is locked still shows GitHub, marked "locked"](docs/screenshots/locked.png)

- `bw` on its own offers to unlock, lock or sync the vault.
- Results show the website's icon, fetched from Bitwarden's icon service and kept in `$XDG_RUNTIME_DIR`, which is wiped at logout.

It never sees your master password, and it never writes a secret to disk.

## Requirements

- KDE Plasma 6 on Wayland. Tested on Plasma 6.8. The clipboard uses `ext-data-control-v1` (KWin from Plasma 6.4) or `wlr-data-control-unstable-v1` (KWin from Plasma 5.25).
- rbw, tested with 1.15, logged in and with a graphical pinentry such as `pinentry-qt`.
- `curl` for website icons, which the Nix package provides.

## Install with home-manager

```nix
{
  inputs.krunner-vault.url = "git+ssh://git@git.fnune.com/fnune/krunner-vault";

  # in a home-manager configuration
  imports = [ inputs.krunner-vault.homeManagerModules.default ];
  programs.krunner-vault = {
    enable = true;
    settings.source = [
      {
        name = "Bitwarden";
        backend = "rbw";
        trigger = "bw";
        command = "${pkgs.rbw}/bin/rbw";
      }
    ];
  };
}
```

The module installs the KRunner plugin file and the D-Bus activation file, writes the configuration, and stops a running instance so the next search starts the new one. KRunner loads a newly installed plugin the next time it starts (`kquitapp6 krunner`). To open KRunner showing only this plugin, bind `krunner-vault show` to a global shortcut.

## Configuration

`~/.config/krunner-vault/config.toml`. Every key is optional; without the file, the plugin searches one rbw vault named Bitwarden with the trigger `bw`.

```toml
[clipboard]
clear_after_seconds = 30   # 0 keeps secrets until something else is copied
clear_on_paste = true

[icons]
websites = true
service = "https://icons.bitwarden.net"

[[source]]
name = "Bitwarden"         # shown as the result category
backend = "rbw"
trigger = "bw"             # "" mixes this source into every KRunner search
icon = "dialog-password"   # shown when a result has no website icon
command = "rbw"            # path to rbw
profile = ""               # RBW_PROFILE, for a second rbw account
```

Each `[[source]]` is searched separately, and several can be configured at once. A query that starts with a source's trigger searches only that source. When every source has a trigger, KRunner only asks the plugin about queries that start with one, and `krunner-vault show` searches all sources without one.

## Privacy

- Item names, usernames, URLs and folders are kept in memory after the vault locks, so that you can search before unlocking. They are dropped when the rbw agent stops.
- To know which items have a one-time code, the plugin reads each login once with `rbw get` while the vault is unlocked, and keeps only whether a code exists. It skips items that ask for the master password again.
- Website icons tell Bitwarden's icon service which websites you search for, as the official Bitwarden apps do. Set `icons.websites = false` to turn them off.

## Development

`nix develop` sets up the toolchain, or `direnv allow` with the `.envrc` of your choice. `just` lists the recipes:

- `just check` runs formatting, clippy and the unit tests.
- `just test-desktop` tests the clipboard against the running Wayland session and Klipper. It overwrites the clipboard.
- `just screenshots` regenerates the screenshots in `docs/screenshots` from a fake vault, in a KWin session of its own that never shows on screen.

## License

MIT, see [LICENSE](LICENSE).

The screenshots' background is Plasma's default wallpaper, Hanabi by Krystian Zajdel, under [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/).
