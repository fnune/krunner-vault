#!/usr/bin/env bash
set -euo pipefail

here="$(dirname "$(readlink -f "$0")")"
root="$(dirname "$here")"
out="$root/docs/screenshots"
work="$(mktemp --directory)"
trap 'rm --recursive --force "$work"' EXIT

find_data() {
    local dir
    for dir in ${XDG_DATA_DIRS//:/ } /usr/share; do
        if [ -e "$dir/$1" ]; then
            echo "$dir/$1"
            return
        fi
    done
    echo "$1 is not in XDG_DATA_DIRS" >&2
    exit 1
}

wallpaper="$(find_data wallpapers/Next/contents/images_dark/5120x2880.png)"

cargo build --release --quiet --manifest-path "$root/Cargo.toml"

mkdir --parents "$out" "$work/raw" "$work/config/krunner-vault" "$work/cache/rbw" \
    "$work/data/krunner/dbusplugins" "$work/state"
echo '{"entries": []}' >"$work/cache/rbw/db.json"
echo unlocked >"$work/rbw-state"
sed "s/@version@/screenshots/" "$root/data/krunner-vault.desktop" \
    >"$work/data/krunner/dbusplugins/krunner-vault.desktop"
mkdir "$work/services"
for service in org.kde.krunner org.kde.ActivityManager; do
    cp "$(find_data "dbus-1/services/$service.service")" "$work/services/"
done
cat >"$work/bus.conf" <<EOF
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:tmpdir=$work</listen>
  <auth>EXTERNAL</auth>
  <servicedir>$work/services</servicedir>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
EOF
cat >"$work/config/krunner-vault/config.toml" <<EOF
[executables]
rbw = "$here/fake-rbw"

[[source]]
name = "Bitwarden"
trigger = "bw"
backend = "rbw"
EOF

env --unset=DISPLAY --unset=WAYLAND_DISPLAY \
    XDG_CONFIG_HOME="$work/config" \
    XDG_DATA_HOME="$work/data" \
    XDG_CACHE_HOME="$work/cache" \
    XDG_STATE_HOME="$work/state" \
    KWIN_SCREENSHOT_NO_PERMISSION_CHECKS=1 \
    QT_SCALE_FACTOR=2 \
    KV_BINARY="$root/target/release/krunner-vault" \
    KV_RAW="$work/raw" \
    FAKE_RBW_STATE="$work/rbw-state" \
    dbus-run-session --config-file="$work/bus.conf" -- \
    kwin_wayland --virtual --no-lockscreen --width 3200 --height 2000 \
    --socket "krunner-vault-screenshots-$$" --exit-with-session "$here/session.sh"

for raw in "$work/raw"/*.png; do
    name="$(basename "$raw" .png)"
    magick "$raw" -fuzz 1% -trim +repage \
        \( +clone -background black -shadow 50x16+0+8 \) +swap -background none -layers merge +repage \
        "$work/$name-shadow.png"
    size="$(magick identify -format '%[fx:w+240]x%[fx:h+240]' "$work/$name-shadow.png")"
    magick "$wallpaper" -resize "$size^" -gravity center -extent "$size" \
        "$work/$name-shadow.png" -gravity center -composite \
        "$out/$name.png"
    echo "$out/$name.png"
done
