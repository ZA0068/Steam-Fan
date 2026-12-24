#!/usr/bin/env bash
# Build Steam-Fan and install it for this user.
#   ./install.sh            build, install, point the Steam menu entry at Steam-Fan
#   ./install.sh --no-steam-menu   leave Steam's menu entry alone
set -euo pipefail
cd "$(dirname "$(readlink -f "$0")")"

command -v cargo > /dev/null || { echo "Rust is missing: sudo pacman -S rustup && rustup default stable"; exit 1; }
# the window needs WebKitGTK; on Arch: sudo pacman -S --needed webkit2gtk-4.1
if ! pkg-config --exists webkit2gtk-4.1 2> /dev/null; then
    echo "The library window needs WebKitGTK. Install it with:"
    echo "    sudo pacman -S --needed webkit2gtk-4.1"
    exit 1
fi

# The interface (ui/dist) comes ready-built. Rebuild it only if you changed ui/src
# and have Node.js: (cd ui && npm install && npm run build)

echo "== Building (first time takes a few minutes)"
cargo build --release

BIN=$HOME/.local/bin
APPS=$HOME/.local/share/applications
ICONS=$HOME/.local/share/icons/hicolor/scalable/apps
mkdir -p "$BIN" "$APPS" "$ICONS"
install -m 755 target/release/steam-fan "$BIN/steam-fan"
install -m 755 target/release/steam-fan-app "$BIN/steam-fan-app"
# the server program Steam-Fan sends to Steam-Fan-Server (Settings > Update server): standalone,
# so it runs in the NAS's container. Needs zig for its C parts.
if command -v zig > /dev/null && command -v rustup > /dev/null; then
    echo "== Building the server program Steam-Fan can send to the NAS"
    if scripts/build-server.sh > /dev/null; then
        install -m 755 target/x86_64-unknown-linux-musl/release/steam-fan-server "$BIN/steam-fan-server"
    else
        echo "!! The server program didn't build: Settings > Update server won't be offered (scripts/build-server.sh says why)"
    fi
else
    echo "-- No zig here: Settings > Update server needs it to build the server program (sudo pacman -S zig)"
fi
# icon name without "steam-" in front: icon themes fall back from "steam-fan" to "steam"
install -m 644 packaging/steam-fan.svg "$ICONS/dev.zain.steamfan.svg"
rm -f "$ICONS/steam-fan.svg" "$APPS/steam-fan.desktop"
# named like the window (steam-fan-app), so the taskbar matches window and entry
# full path: the app menu doesn't always know about ~/.local/bin
sed "s#^Exec=steam-fan-app#Exec=$BIN/steam-fan-app#" packaging/steam-fan.desktop > "$APPS/steam-fan-app.desktop"
chmod 644 "$APPS/steam-fan-app.desktop"
command -v update-desktop-database > /dev/null && update-desktop-database "$APPS" || true
command -v gtk-update-icon-cache > /dev/null && gtk-update-icon-cache -q "$HOME/.local/share/icons/hicolor" 2> /dev/null || true
echo "== Installed steam-fan, steam-fan-app (and steam-fan-server, to send to the NAS) and the Steam-Fan menu entry"

if [[ ${1:-} != --no-steam-menu ]]; then
    # Starting Steam from the menu first adds new shelf games to the library.
    for f in /usr/share/applications/steam.desktop "$HOME/.config/autostart/steam.desktop"; do
        [[ -f $f ]] || continue
        out=$APPS/steam.desktop
        [[ $f == *autostart* ]] && out=$f
        sed -E "s#^Exec=(/usr/bin/)?steam( |$)#Exec=$BIN/steam-fan steam\2#; s#^Exec=$HOME/.local/bin/steam-fangames( |$)#Exec=$BIN/steam-fan steam\1#" \
            "$f" > "$out.new" && mv "$out.new" "$out"
    done
    echo "== Steam's menu entry now starts Steam through Steam-Fan"
fi

# Move Steam's library entries over from the old scripts, then retire the scripts.
old=(fan-sync fan-fetch fan-remove fan-remove-here steam-fangames)
if pgrep -x steam > /dev/null || pgrep -x steamwebhelper > /dev/null; then
    echo "!! Steam is running: the old scripts are kept for now."
    echo "   Quit Steam, then run: steam-fan sync   and run ./install.sh again."
elif "$BIN/steam-fan" sync; then
    for s in "${old[@]}"; do rm -f "$BIN/$s"; done
    rm -f "$HOME/.local/share/kio/servicemenus/fan-games-menu.desktop"
    echo "== Old scripts removed (copies are in legacy/)"
else
    echo "!! steam-fan sync failed; the old scripts are kept. Open Steam-Fan to check the settings."
fi
echo "Done. Open Steam-Fan from the app menu, or run: steam-fan"
