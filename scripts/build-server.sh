#!/usr/bin/env bash
# Build Steam-Fan-Server as one standalone file (static, musl). It runs in the NAS's container
# whatever system libraries that has, so Steam-Fan can send it to the server: Settings >
# Steam-Fan-Server > Update server. install.sh puts it next to steam-fan-app.
#
#   scripts/build-server.sh     → target/x86_64-unknown-linux-musl/release/steam-fan-server
#
# Needs Rust's musl target (added here if missing) and zig, which compiles the C parts
# (SQLite, bzip2, zstd, xz) for musl: sudo pacman -S zig. Without zig, musl-gcc does it
# (GitHub's release build: apt install musl-tools).
set -euo pipefail
cd "$(dirname "$(readlink -f "$0")")/.."
T=x86_64-unknown-linux-musl
command -v zig > /dev/null || command -v musl-gcc > /dev/null || { echo "zig is missing (it compiles the server's C parts): sudo pacman -S zig"; exit 1; }
rustup target list --installed | grep -qx "$T" || rustup target add "$T"
if ! command -v zig > /dev/null; then
    CC_x86_64_unknown_linux_musl=musl-gcc cargo build --release --locked --target "$T" -p steam-fan-server
    echo "target/$T/release/steam-fan-server"
    exit 0
fi

# zig as the C compiler, aimed at musl. The build scripts add their own target flag in Rust's
# spelling, which zig doesn't take: left out.
mkdir -p target
CC_WRAP="$PWD/target/zig-cc-musl"
cat > "$CC_WRAP" << 'EOF'
#!/bin/sh
skip=0
for a; do
    shift
    if [ "$skip" = 1 ]; then skip=0; continue; fi
    case "$a" in
        --target=*) continue ;;
        -target) skip=1; continue ;;
    esac
    set -- "$@" "$a"
done
exec zig cc -target x86_64-linux-musl "$@"
EOF
chmod +x "$CC_WRAP"

CC_x86_64_unknown_linux_musl="$CC_WRAP" cargo build --release --locked --target "$T" -p steam-fan-server
echo "target/$T/release/steam-fan-server"
