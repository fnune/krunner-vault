# krunner-vault

A KRunner plugin that searches your password managers and copies a secret to the clipboard. It runs as a D-Bus runner on KDE Plasma 6 under Wayland. The first supported password manager is [rbw](https://github.com/doy/rbw), an unofficial Bitwarden client.

![Searching for "git" shows GitHub, GitLab and a self-hosted Git server, and buttons to open the item, copy the username, copy the password and copy the one-time code](docs/screenshots/search.png)

## Usage

- `bw <query>` in KRunner searches the vault. `krunner-vault show` opens KRunner with only this plugin, where the query needs no trigger.
- `bw` alone lists "Unlock", "Lock" and "Sync" for the vault.
- A query matches item names, usernames, website hosts and folders. Every word must match.

## Actions

| Input                        | Login                                        | Secure note, card, identity |
| ---------------------------- | -------------------------------------------- | --------------------------- |
| Enter                        | Copy password                                | Open in web vault           |
| Shift+Enter, "Open in vault" | Open in web vault                            |                             |
| "Copy username"              | Copy username, when the item has one         |                             |
| "Copy password"              | Copy password                                |                             |
| "Copy one-time code"         | Copy the current code, when the item has one |                             |

KRunner shows the buttons on the selected result. Tab moves through them and Enter runs the highlighted one.

![Searching for "mail" shows Proton Mail with a button for its one-time code, and Fastmail](docs/screenshots/one-time-code.png)

## Clipboard

- Passwords and one-time codes are offered with the `x-kde-passwordManagerHint` MIME type set to `secret`. Klipper does not store them in its history. Usernames are copied as plain text.
- The clipboard is cleared 0.5 seconds after the first paste, or after `clear_after_seconds` (default 30), whichever comes first.

![After copying GitHub's username and then its password, Klipper keeps only the username and says the clipboard holds sensitive data](docs/screenshots/clipboard.png)

## Locked vault

- After the first unlock of the rbw agent, the item index stays in memory when the vault locks. Results are marked "locked".
- An action on a locked result runs `rbw unlock` first, which asks for the master password through rbw's pinentry.
- The index is dropped when the rbw agent stops.

![A search while the vault is locked still shows GitHub, marked "locked"](docs/screenshots/locked.png)

## Website icons

Fetched from `icons.service` (default `https://icons.bitwarden.net`) and stored in `$XDG_RUNTIME_DIR/krunner-vault/icons`, which is cleared at logout. A result without one shows the source's `icon`.

## Requirements

- KDE Plasma 6 on Wayland. Tested on Plasma 6.8. The clipboard uses `ext-data-control-v1` (KWin from Plasma 6.4) or `wlr-data-control-unstable-v1` (KWin from Plasma 5.25).
- rbw, tested with 1.15, logged in and with a graphical pinentry such as `pinentry-qt`.
- `curl` for website icons, which the Nix package provides.

## Installation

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

- The plugin never handles the master password: rbw's pinentry asks for it. Secrets are held only in memory, and zeroed when dropped.
- Item names, usernames, URLs and folders stay in memory while the rbw agent runs, including while the vault is locked.
- To know which items have a one-time code, the plugin reads each login once with `rbw get` while the vault is unlocked, and keeps only whether a code exists. It skips items that ask for the master password again.
- Website icons tell the icon service which websites are in the vault, as the official Bitwarden apps do. `icons.websites = false` turns them off.

## Development

`nix develop` sets up the toolchain, or `direnv allow` with the `.envrc` of your choice. `just` lists the recipes:

- `just check` runs formatting, clippy and the unit tests.
- `just test-desktop` tests the clipboard against the running Wayland session and Klipper. It overwrites the clipboard.
- `just screenshots` regenerates the screenshots in `docs/screenshots` from a fake vault, in a KWin session of its own that never shows on screen.

## License

MIT, see [LICENSE](LICENSE).

The screenshots' background is Plasma's default wallpaper, Hanabi by Krystian Zajdel, under [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/).
