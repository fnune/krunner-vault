# krunner-vault

A KRunner plugin that searches your password managers and copies a secret to the clipboard. It runs as a D-Bus runner on KDE Plasma 6 under Wayland.

It is in early development and does not work yet.

## Planned behaviour

- Searches several password managers at once. The first backend is [rbw](https://github.com/doy/rbw), an unofficial Bitwarden client.
- Copies passwords, usernames and one-time codes. Copied secrets carry KDE's password hint, so Klipper keeps them out of its history, and are cleared from the clipboard once pasted or after a timeout.
- Keeps item names searchable in memory after a vault locks, and asks to unlock only when you pick an item.
- Never handles your master password: unlocking goes through the password manager's own prompt.

## Development

`nix develop` sets up the toolchain, or `direnv allow` with the `.envrc` of your choice. `just` lists the recipes, and `just check` runs formatting, lint and tests.

## License

MIT, see [LICENSE](LICENSE).
