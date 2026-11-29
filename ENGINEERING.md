# Engineering principles

## Stack

- Rust, pinned in `rust-toolchain.toml`: one static-ish binary with no runtime to drift underneath it.
- cargo, `cargo fmt`, `cargo clippy` with warnings as errors, and `cargo test`.
- Installed through the Nix flake and its home-manager module, from a release's static x86_64 build with `install.sh`, or from source with `cargo build` and `install.sh`. Tagged releases with git-cliff changelogs, the static build and a source archive.
- Dependencies are updated by hand with `just update`.

## Calm tool

The plugin answers a search and gets out of the way. It never prompts on its own: unlocking happens only when the user runs an action, never while typing.

- A feature earns its place or it does not ship.
- Plain copy, ordinary words, predictable defaults.
- Failures are shown in KRunner as a result that says what went wrong and what to do next.

## Security rules

- The master password never passes through this program. Unlocking runs the backend's own prompt, such as rbw's pinentry.
- Secrets are fetched only when the user runs an action, held in zeroized buffers, and never written to disk, logs or caches.
- The search index holds names, usernames, URLs and folders only. Hidden fields and items that ask for the master password again are never indexed. It lives in memory and is dropped when the session ends or the backend's agent stops.
- Secrets reach the clipboard only through a selection this program owns, offering `x-kde-passwordManagerHint` so clipboard managers skip them. If that is not possible, copying fails with a message; there is no fallback that would leak into clipboard history.
- Clearing removes the clipboard content only while this program still owns the selection, never something copied since.
- D-Bus exposes only the `org.kde.krunner1` interface. There is no method that returns a secret.
- Every dependency can read secrets: few dependencies, each justified, lock file committed.

## Testability through injection

- Volatile dependencies sit behind traits owned by the code that uses them: password manager backends, the clipboard, time and configuration.
- Search, ranking and clipboard-clearing decisions are pure functions and are unit-tested.
- `src/main.rs` is the only place that knows the concrete implementations. Wire by hand.
- Tests use hand-written fakes, never mocking libraries.

## Strict types and boundaries

- Clippy with `-D warnings`. Escape hatches are fixed, not papered over.
- Backend output, the config file and D-Bus arguments are parsed into types where they enter.
- Errors carry context: what was attempted, on which source or item, and what failed. No silent catches.

## Code comments

- Code is self-evident through naming and structure. A test named after the reason replaces a comment.
- A comment is justified only by a non-obvious why that no test can hold.

## Dependencies

- The standard library first. Under 50 lines, write it.
- Every new dependency needs a reason in its commit message: what it saves, its transitive tree, and its maintenance.
- Commit `Cargo.lock` and `flake.lock`.

## Facts the code relies on

- KRunner talks to D-Bus runners through `org.kde.krunner1`, registered by a desktop file in `share/krunner/dbusplugins/` with `X-Plasma-API=DBus`.
- KRunner calls `Config` only when the plugin file says `X-Plasma-API=DBus2`, and skips the trigger-word filter in single-runner mode (`displaySingleRunner`), so `Match` must handle queries with and without a trigger.
- A background process can set the Wayland clipboard only through a data-control protocol: `ext-data-control-v1` on KWin from Plasma 6.4, `wlr-data-control-unstable-v1` on KWin from Plasma 5.25.
- Klipper reads only `x-kde-passwordManagerHint` from a selection that offers it, so its read does not count as a paste.
- Bitwarden encrypts item names, so nothing is searchable before the first unlock of a session.
- `rbw list` and `rbw get` start the pinentry when the vault is locked; `rbw unlocked` never does, and reports a stopped agent as "agent not running".
- rbw keeps the master-password re-prompt flag unencrypted in its cache database, and its agent prompts for the master password whenever such an item is decrypted.
- `rbw --version` prints `rbw <version>`; `op --version` prints only the version, such as `2.32.0`.
- `op whoami` never prompts. It fails with "account is not signed in" when the CLI is not authorized, and with "connecting to desktop app" when the 1Password app is not running.
- With the app integration, `op signin` asks through the 1Password app, and the authorization covers later `op` commands started by the same process.
- `op item list --format json` gives each item's `id`, `title`, `vault`, `category`, `additional_information` (the username for a login) and `urls`. `op read op://<vault>/<item>/<field>` accepts IDs, and a login's fields have the IDs `username` and `password`.
- Vaultwarden and self-hosted Bitwarden serve website icons at `<base_url>/icons/<host>/icon.png`.

## Checks

- `nix develop` sets up everything.
- `just check` before committing: formatting, lint and tests.

## Commits and writing

- Conventional Commits, imperative mood, subject under 72 characters, a body that explains why.
- No value-judgement words such as "improve" or "robust", no vague qualifiers, no AI attribution.
- Sentence-case headings, no em-dashes, one line per paragraph in markdown.
