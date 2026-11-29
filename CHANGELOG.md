## [0.3.0] - 2026-11-29

### Features

- Start the 1Password app when unlocking without it
- Keep each source's last list searchable across locks and restarts
- [**breaking**] Reshape the configuration around executables and per-source icons
- [**breaking**] Name a source's account with one key for every backend
## [0.2.0] - 2026-11-29

### Features

- Publish a static x86_64 build with an install script
## [0.1.0] - 2026-11-28

### Features

- Search rbw vaults from KRunner and copy secrets
- Use Bitwarden's icons for a result's buttons
- Add a copy-password button and order the buttons as Bitwarden does
- Add a 1Password backend, and fetch icons from each source's own service
- Refuse a source command that is not the backend's CLI

### Bug fixes

- Keep the search order when results score the same
- *(nix)* Reload the session bus so KRunner can start a new install
- Keep a slow list running instead of timing out every search
- Wait briefly for a search's icons, and reuse icons already downloaded
