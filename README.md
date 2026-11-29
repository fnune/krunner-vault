# krunner-vault

A KRunner plugin that searches your password managers and copies a secret to the clipboard. It runs as a D-Bus runner on KDE Plasma 6 under Wayland. Supported backends:

- `rbw`: Bitwarden and Vaultwarden through [rbw](https://github.com/doy/rbw), an unofficial Bitwarden client.
- `1password`: 1Password through its CLI, [`op`](https://developer.1password.com/docs/cli/).

![Searching for "git" shows GitHub, GitLab and a self-hosted Git server, and buttons to open the item, copy the username, copy the password and copy the one-time code](docs/screenshots/search.png)

## Usage

- `<trigger> <query>` in KRunner searches one source, such as `bw github` or `1p github`. `krunner-vault show` opens KRunner with only this plugin, where a query without a trigger searches every source.
- A trigger alone lists "Unlock", "Lock" and "Sync" for its source. For 1Password, "Sync" reloads the item list.
- A query matches item names, usernames, website hosts and folders. Every word must match.

## Actions

| Input                        | Login                                        | Secure note, card, identity |
| ---------------------------- | -------------------------------------------- | --------------------------- |
| Enter                        | Copy password                                | Open in vault               |
| Shift+Enter, "Open in vault" | Open in vault                                |                             |
| "Copy username"              | Copy username, when the item has one         |                             |
| "Copy password"              | Copy password                                |                             |
| "Copy one-time code"         | Copy the current code, when the item has one |                             |

KRunner shows the buttons on the selected result. Tab moves through them and Enter runs the highlighted one.

"Open in vault" opens the Bitwarden web vault at rbw's `ui_url` or `base_url`, or a `start.1password.com` link that opens the item in the 1Password app.

![Searching for "mail" shows Proton Mail with a button for its one-time code, and Fastmail](docs/screenshots/one-time-code.png)

## Clipboard

- Passwords and one-time codes are offered with the `x-kde-passwordManagerHint` MIME type set to `secret`. Klipper does not store them in its history. Usernames are copied as plain text.
- The clipboard is cleared 0.5 seconds after the first paste, or after `clear_after_seconds` (default 30), whichever comes first.

![After copying GitHub's username and then its password, Klipper keeps only the username and says the clipboard holds sensitive data](docs/screenshots/clipboard.png)

## Locked vault

- The last list of items stays searchable when the vault locks, when the rbw agent stops or the 1Password app quits, and when the plugin restarts. Results are marked "locked".
- An action on a locked result unlocks first: `rbw unlock` asks through rbw's pinentry, and `op signin` through the 1Password app. When the 1Password app is not running, unlocking starts it with `1password --silent` and waits up to 30 seconds for it.
- Each source's last list is saved in `$XDG_RUNTIME_DIR/krunner-vault/index`, which is cleared at logout. After logging in, a source is searchable once it has been unlocked.

![A search while the vault is locked still shows GitHub, marked "locked"](docs/screenshots/locked.png)

## Website icons

Fetched from the source's icon service and stored in `$XDG_RUNTIME_DIR/krunner-vault/icons`, which is cleared at logout. A result without one shows the source's `icon`.

| Source                                           | Icon service                                                    |
| ------------------------------------------------ | --------------------------------------------------------------- |
| `rbw`, Bitwarden cloud                           | `https://icons.bitwarden.net/{host}/icon.png`                   |
| `rbw`, Bitwarden EU cloud                        | `https://icons.bitwarden.eu/{host}/icon.png`                    |
| `rbw`, any other `base_url`, such as Vaultwarden | `<base_url>/icons/{host}/icon.png`                              |
| `1password`                                      | `https://c.1password.com/richicons/images/login/120/{host}.png` |

A source's `website_icons` chooses another service with a URL, or turns its icons off with `false`:

```toml
[[source]]
name = "Bitwarden"
backend = "rbw"
website_icons = false
```

## Requirements

- KDE Plasma 6 on Wayland. Tested on Plasma 6.8. The clipboard uses `ext-data-control-v1` (KWin from Plasma 6.4) or `wlr-data-control-unstable-v1` (KWin from Plasma 5.25).
- For `rbw`: rbw, tested with 1.15, logged in and with a graphical pinentry such as `pinentry-qt`.
- For `1password`: `op` 2, signed in to the account once, with "Integrate with 1Password CLI" turned on in the 1Password app's developer settings. Written against `op` 2.32 and tested with a fake `op`.
- `curl` for website icons. The Nix package brings its own.

## Installation

Each method installs the program, the KRunner plugin file and the D-Bus activation file, then stops a running instance so the next search starts the new one. KRunner loads a newly installed plugin the next time it starts: `kquitapp6 krunner`. To open KRunner showing only this plugin, bind `krunner-vault show` to a global shortcut.

### Release binary

A static build for x86_64 Linux, installed into `~/.local`:

```sh
curl --location --remote-name https://github.com/fnune/krunner-vault/releases/latest/download/krunner-vault-x86_64-linux.tar.gz
curl --location --remote-name https://github.com/fnune/krunner-vault/releases/latest/download/SHA256SUMS
sha256sum --check --ignore-missing SHA256SUMS
tar --extract --gzip --file krunner-vault-x86_64-linux.tar.gz
krunner-vault-x86_64-linux/install.sh
```

`gh attestation verify krunner-vault-x86_64-linux.tar.gz --repo fnune/krunner-vault` checks that GitHub Actions built the archive from this repository.

### From source

With Rust from [rustup](https://rustup.rs), which installs the pinned toolchain from `rust-toolchain.toml`:

```sh
git clone https://github.com/fnune/krunner-vault
cd krunner-vault
cargo build --release --locked
./install.sh
```

`install.sh` installs into `PREFIX`, which defaults to `~/.local`. `install.sh --uninstall` removes the installed files.

### Nix and home-manager

```nix
{
  inputs.krunner-vault.url = "github:fnune/krunner-vault";

  # in a home-manager configuration
  imports = [ inputs.krunner-vault.homeManagerModules.default ];
  programs.krunner-vault = {
    enable = true;
    settings = {
      executables.rbw = "${pkgs.rbw}/bin/rbw";
      source = [
        {
          name = "Bitwarden";
          backend = "rbw";
          trigger = "bw";
        }
      ];
    };
  };
}
```

The module also writes `settings` to the configuration file.

## Configuration

`~/.config/krunner-vault/config.toml`. Every key is optional. Without the file, the plugin searches one rbw vault named Bitwarden with the trigger `bw`.

```toml
[clipboard]
clear_after_seconds = 30
clear_on_paste = true

[executables]
rbw = "/usr/bin/rbw"

[[source]]
name = "Bitwarden"
backend = "rbw"
trigger = "bw"

[[source]]
name = "Work"
backend = "rbw"
trigger = "work"
profile = "work"
website_icons = false

[[source]]
name = "1Password"
backend = "1password"
trigger = "1p"
```

### `[clipboard]`

| Key                   | Default | Value                                                                                  |
| --------------------- | ------- | -------------------------------------------------------------------------------------- |
| `clear_after_seconds` | `30`    | Seconds after copying before the clipboard is cleared. `0` never clears it on a timer. |
| `clear_on_paste`      | `true`  | Clears the clipboard half a second after the first paste.                              |

### `[executables]`

Where each program is. A value is a program name, looked up in the plugin's `PATH`, or an absolute path. It runs without a shell, so `~`, variables and arguments are not allowed. D-Bus starts the plugin, so its `PATH` can differ from your shell's.

| Key         | Default     | Program                                                          |
| ----------- | ----------- | ---------------------------------------------------------------- |
| `rbw`       | `rbw`       | rbw, for every `rbw` source                                      |
| `op`        | `op`        | The 1Password CLI, for every `1password` source                  |
| `1password` | `1password` | The 1Password app, which unlocking starts when it is not running |

Before a program's first use, the plugin runs it with `--version` and refuses it unless it answers like rbw (`rbw <version>`) or `op` (a bare version such as `2.32.0`).

### `[[source]]`

One table per vault. Sources are searched separately, and several can be configured at once.

| Key             | Backends    | Default             | Value                                                                                                                        |
| --------------- | ----------- | ------------------- | ---------------------------------------------------------------------------------------------------------------------------- |
| `name`          | all         | required            | The result category. Also names the source's saved list.                                                                     |
| `backend`       | all         | required            | `"rbw"` or `"1password"`.                                                                                                    |
| `trigger`       | all         | none                | One word. A query that starts with it searches only this source. Without one, the source is mixed into every KRunner search. |
| `fallback_icon` | all         | `"dialog-password"` | KDE icon for results without a website icon.                                                                                 |
| `website_icons` | all         | `true`              | `true` uses the backend's icon service, `false` turns icons off, and an `https` URL containing `{host}` uses that service.   |
| `profile`       | `rbw`       | none                | Sets `RBW_PROFILE`, for a second rbw account.                                                                                |
| `account`       | `1password` | none                | Passed as `op --account`, for when `op` knows several accounts.                                                              |

When every source has a trigger, KRunner only asks the plugin about queries that start with one, and `krunner-vault show` searches all sources without one. In 1Password, a result's folder is its vault.

## Privacy

- The plugin never handles the master password: rbw's pinentry or the 1Password app asks for it. Secrets are held only in memory, and zeroed when dropped.
- Item names, usernames, URLs and folders, and whether each login has a one-time code, are saved as JSON with mode `0600` in `$XDG_RUNTIME_DIR/krunner-vault/index`, which lives in memory and is cleared at logout. Passwords, codes and notes are never saved.
- To know which items have a one-time code, the plugin reads each login once while the vault is unlocked (`rbw get`, `op item get`), and keeps only whether a code exists. With rbw it skips items that ask for the master password again.
- Passwords and usernames from 1Password are read one field at a time with `op read`.
- Website icons tell the icon service which websites are in the vault, as the password managers' own apps do. Each source uses its own manager's service. A source's `website_icons = false` turns them off.

## Development

`nix develop` sets up the toolchain, or `direnv allow` with the `.envrc` of your choice. `just` lists the recipes:

- `just check` runs formatting, clippy and the unit tests.
- `just test-desktop` tests the clipboard against the running Wayland session and Klipper. It overwrites the clipboard.
- `just screenshots` regenerates the screenshots in `docs/screenshots` from a fake vault, in a KWin session of its own that never shows on screen.

## License

MIT, see [LICENSE](LICENSE).

The screenshots' background is Plasma's default wallpaper, Hanabi by Krystian Zajdel, under [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/).
