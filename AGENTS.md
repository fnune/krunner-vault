# Working on krunner-vault

A KRunner D-Bus plugin that searches password managers and copies secrets to the Wayland clipboard. Read [ENGINEERING.md](ENGINEERING.md) first: it sets the stack, the security rules and the conventions this repository follows.

## Map

- `src/main.rs`: the composition root, where the configured backends, the clipboard and the D-Bus runner are wired.

## Before calling work done

- `just check`
- A change to dependencies updates `Cargo.lock`, and `nix build` still succeeds.
