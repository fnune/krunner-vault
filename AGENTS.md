# Working on krunner-vault

A KRunner D-Bus plugin that searches password managers and copies secrets to the Wayland clipboard. Read [ENGINEERING.md](ENGINEERING.md) first: it sets the stack, the security rules and the conventions this repository follows.

## Map

- `src/main.rs`: the composition root, where the configured backends, the clipboard and the D-Bus runner are wired.
- `src/runner.rs`: query scoping, per-source lock state and index, the one-time-code scan, and what each action does. Tests with fakes in `src/runner/tests.rs`.
- `src/backend.rs`: the `Backend` trait a password manager implements. `src/rbw.rs` implements it with the rbw CLI and `src/onepassword.rs` with `op`. `src/cli.rs` runs their commands with timeouts and zeroed output.
- `src/index.rs`: search and ranking over item metadata. `src/saved.rs`: each source's last list in `$XDG_RUNTIME_DIR`.
- `src/clipboard.rs`: the Wayland thread that owns the selection and clears it.
- `src/dbus.rs`: the `org.kde.krunner1` interface. `src/desktop.rs`: notifications, the OpenURI portal and `displaySingleRunner`.
- `src/icons.rs`: website icons fetched with curl into `$XDG_RUNTIME_DIR`, from each source's icon service.
- `data/`: the KRunner plugin file and the D-Bus activation file. `install.sh` installs them with the binary outside Nix. `nix/module.nix`: the home-manager module.
- `screenshots/`: `just screenshots`, which starts a nested KWin with its own session bus and a fake rbw (`fake-rbw`, `vault.json`) and writes `docs/screenshots`.

## Before calling work done

- `just check`
- `just test-desktop` after a change to the clipboard, in a Wayland session with wl-paste.
- A change to dependencies updates `Cargo.lock`, and `nix build` still succeeds.
