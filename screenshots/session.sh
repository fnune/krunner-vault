#!/usr/bin/env bash
set -euo pipefail

: "${KV_BINARY:?}" "${KV_RAW:?}" "${FAKE_RBW_STATE:?}"

trap 'kill $(jobs -p) 2>/dev/null || true' EXIT

github="item/0/0b6c1f0e-1d2a-4a8e-9f3b-000000000001"

wait_for_name() {
    for _ in $(seq 300); do
        if busctl --user status "$1" >/dev/null 2>&1; then
            return
        fi
        sleep 0.1
    done
    echo "$1 did not appear on the session bus" >&2
    exit 1
}

plugin() {
    busctl --user call com.fnune.KRunnerVault /runner org.kde.krunner1 "$@" >/dev/null
}

krunner_shot() {
    local name="$1" query="$2"
    busctl --user call org.kde.krunner /App org.kde.krunner.App querySingleRunner ss krunner-vault "$query"
    sleep 2
    spectacle --background --nonotify --fullscreen --output "$KV_RAW/$name.png"
    kquitapp6 krunner >/dev/null 2>&1 || true
    sleep 1
}

export QT_QPA_PLATFORM=wayland
dbus-update-activation-environment WAYLAND_DISPLAY QT_QPA_PLATFORM XDG_CONFIG_HOME XDG_DATA_HOME \
    XDG_CACHE_HOME XDG_STATE_HOME KWIN_SCREENSHOT_NO_PERMISSION_CHECKS QT_SCALE_FACTOR

plasma-apply-colorscheme BreezeDark >/dev/null
plasma-apply-desktoptheme breeze-dark >/dev/null

"$KV_BINARY" serve &
wait_for_name com.fnune.KRunnerVault

for round in 1 2; do
    plugin Match s git
    plugin Match s mail
    if [ "$round" = 1 ]; then
        sleep 4
    fi
done

krunner_shot search git
krunner_shot one-time-code mail

echo locked >"$FAKE_RBW_STATE"
sleep 3
krunner_shot locked git
echo unlocked >"$FAKE_RBW_STATE"
sleep 3

plasmashell --no-respawn >/dev/null 2>&1 &
wait_for_name org.kde.klipper
sleep 3
plugin Run ss "$github" username
sleep 1
plugin Run ss "$github" ""
sleep 1
busctl --user call org.kde.klipper /klipper org.kde.klipper.klipper showKlipperPopupMenu
sleep 2
spectacle --background --nonotify --activewindow --no-decoration --output "$KV_RAW/clipboard.png"
history="$(busctl --user call org.kde.klipper /klipper org.kde.klipper.klipper getClipboardHistoryMenu)"
if [[ "$history" == *correct-horse-battery-staple* ]]; then
    echo "The copied password reached the clipboard history: $history" >&2
    rm "$KV_RAW/clipboard.png"
    exit 1
fi
