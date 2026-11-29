#!/bin/sh
set -eu

usage="usage: install.sh [--uninstall]

Installs krunner-vault into PREFIX, which defaults to ~/.local. Run it from an
unpacked release, or from the repository after cargo build --release."

prefix="${PREFIX:-$HOME/.local}"
here="$(cd "$(dirname "$0")" && pwd)"
binary="$prefix/bin/krunner-vault"
plugin="$prefix/share/krunner/dbusplugins/krunner-vault.desktop"
service="$prefix/share/dbus-1/services/com.fnune.KRunnerVault.service"

reload() {
    if command -v dbus-send >/dev/null 2>&1; then
        dbus-send --session --type=method_call --dest=org.freedesktop.DBus \
            /org/freedesktop/DBus org.freedesktop.DBus.ReloadConfig || true
    fi
    pkill --exact krunner-vault 2>/dev/null || true
}

case "${1:-}" in
    "") ;;
    --uninstall)
        rm --force "$binary" "$plugin" "$service"
        reload
        echo "Removed krunner-vault from $prefix. Restart KRunner with: kquitapp6 krunner"
        exit 0
        ;;
    *)
        echo "$usage" >&2
        exit 1
        ;;
esac

if [ -x "$here/bin/krunner-vault" ]; then
    built="$here/bin/krunner-vault"
elif [ -x "$here/target/release/krunner-vault" ]; then
    built="$here/target/release/krunner-vault"
else
    echo "No krunner-vault binary next to this script. Build it first with: cargo build --release" >&2
    exit 1
fi
version="$("$built" --version | cut --delimiter=' ' --fields=2)"

install -D --mode=755 "$built" "$binary"
mkdir --parents "$(dirname "$plugin")" "$(dirname "$service")"
sed "s|@version@|$version|" "$here/data/krunner-vault.desktop" >"$plugin"
sed "s|@out@|$prefix|" "$here/data/com.fnune.KRunnerVault.service" >"$service"
chmod 644 "$plugin" "$service"
reload

echo "Installed krunner-vault $version into $prefix. Restart KRunner with: kquitapp6 krunner"
