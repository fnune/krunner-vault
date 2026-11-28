default:
    @just --list

check: lint test

lint:
    cargo fmt --all --check
    cargo clippy --all-targets -- -D warnings

test:
    cargo test

# Clipboard tests against the running Wayland session; they overwrite the clipboard
test-desktop:
    cargo test -- --ignored --test-threads=1

# README screenshots from a fake vault, in a nested KWin session that never shows on screen
screenshots:
    screenshots/take.sh

update:
    cargo update
    nix flake update
    just check

# The source archive a release publishes, written to dist/
release-files tag:
    rm --recursive --force dist
    mkdir dist
    git archive --format=tar.gz --prefix="krunner-vault-{{ tag }}/" --output="dist/krunner-vault-{{ tag }}.tar.gz" "{{ tag }}"

release-create version:
    #!/usr/bin/env bash
    set -euo pipefail
    if [ -n "$(jj diff --summary)" ]; then
        echo "The working copy has changes. Commit them first."
        exit 1
    fi
    jj git fetch
    if [ "$(jj log --no-graph -r 'main' -T commit_id)" != "$(jj log --no-graph -r 'main@origin' -T commit_id)" ]; then
        echo "Local main differs from origin. Push or rebase first."
        exit 1
    fi
    jj new main
    sed -i '0,/^version = ".*"/s//version = "{{ version }}"/' Cargo.toml
    cargo update --workspace --quiet
    touch CHANGELOG.md
    git-cliff --tag "v{{ version }}" --unreleased --prepend CHANGELOG.md
    jj commit -m "chore(release): release v{{ version }}"
    jj bookmark set main -r @-
    jj git push --bookmark main
    git tag "v{{ version }}" "$(jj log --no-graph -r main -T commit_id)"
    git push origin "v{{ version }}"
