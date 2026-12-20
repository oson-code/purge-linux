#!/bin/sh
# Build purge-<version>-linux-<arch>.tar.gz, a prebuilt install for
# distributions without dpkg, into OUT_DIR (default target/). It holds the
# files under files/usr, a MANIFEST of them, and install.sh / uninstall.sh.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
OUT_DIR=${OUT_DIR:-target}
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
ARCH=$(uname -m)
NAME="purge-${VERSION}-linux-${ARCH}"
cargo build --release --workspace
"$ROOT/scripts/build-locales.sh"
STAGE=$(mktemp -d)
trap 'rm -rf "$STAGE"' EXIT
DIR="$STAGE/$NAME"
mkdir -p "$DIR/files" "$OUT_DIR"
"$ROOT/scripts/install.sh" "$DIR/files"
(cd "$DIR/files" && find . -type f | sed 's#^\.##' | LC_ALL=C sort) > "$DIR/MANIFEST"
install -m 755 "$ROOT/packaging/tarball/install.sh" "$DIR/install.sh"
install -m 755 "$ROOT/packaging/tarball/uninstall.sh" "$DIR/uninstall.sh"
install -m 644 "$ROOT/LICENSE" "$DIR/LICENSE"
cat > "$DIR/README.txt" <<TXT
Purge for Linux $VERSION ($ARCH)

Needs GTK 4.18 or newer, libadwaita 1.8 or newer, polkit (pkexec) and curl.

Install:    sudo ./install.sh
Uninstall:  sudo /usr/share/purge/uninstall.sh

On Debian and Ubuntu, prefer the .deb: apt keeps it up to date and Purge's
in-app updates install .deb packages only.
TXT
OUT="$OUT_DIR/$NAME.tar.gz"
# Same order, owner and times for every build of the same files.
tar --sort=name --owner=0 --group=0 --numeric-owner \
  --mtime="@${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct 2>/dev/null || date +%s)}" \
  -C "$STAGE" -czf "$OUT" "$NAME"
echo "built $OUT"
