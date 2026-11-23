#!/bin/sh
# Build target/purge_<version>_<arch>.deb with dpkg-deb. With PURGE_SIGNING_KEY
# (a hex ed25519 secret key file) it also writes the .deb.sig the updater checks.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
ARCH=$(dpkg --print-architecture)
cargo build --release --workspace
"$ROOT/scripts/build-locales.sh"
STAGE=$(mktemp -d)
trap 'rm -rf "$STAGE"' EXIT
"$ROOT/scripts/install.sh" "$STAGE"
mkdir -p "$STAGE/DEBIAN"
SIZE=$(du -sk "$STAGE/usr" | cut -f1)
cat > "$STAGE/DEBIAN/control" <<CTRL
Package: purge
Version: $VERSION
Architecture: $ARCH
Maintainer: Purge for Linux contributors
Installed-Size: $SIZE
Depends: libgtk-4-1 (>= 4.18), libadwaita-1-0 (>= 1.8), pkexec | policykit-1, curl
Recommends: python3-nautilus, gnome-shell-extension-appindicator
Section: utils
Priority: optional
Homepage: https://github.com/jithin-sabu/purge-app
Description: Free up your computer. Safely.
 Clears caches and junk, finds large files and duplicates, and uninstalls
 apps with their leftovers. Files go to the Trash by default.
CTRL
dpkg-deb --root-owner-group --build "$STAGE" "target/purge_${VERSION}_${ARCH}.deb"
if [ -n "${PURGE_SIGNING_KEY:-}" ]; then
  cargo run -q -p purge-cli --release -- sign "$PURGE_SIGNING_KEY" "target/purge_${VERSION}_${ARCH}.deb" > "target/purge_${VERSION}_${ARCH}.deb.sig"
fi
echo "built target/purge_${VERSION}_${ARCH}.deb"
