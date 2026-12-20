#!/bin/sh
# Build purge_<version>_<arch>.deb with dpkg-deb, into OUT_DIR (default
# target/). With PURGE_SIGNING_KEY (a hex ed25519 secret key file) it also
# writes the .deb.sig the updater checks.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
OUT_DIR=${OUT_DIR:-target}
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
ARCH=$(dpkg --print-architecture)
cargo build --release --workspace
"$ROOT/scripts/build-locales.sh"
STAGE=$(mktemp -d)
trap 'rm -rf "$STAGE"' EXIT
chmod 755 "$STAGE"
"$ROOT/scripts/install.sh" "$STAGE"
mkdir -p "$STAGE/DEBIAN" "$OUT_DIR"
SIZE=$(du -sk "$STAGE/usr" | cut -f1)
# The newest glibc symbol the binaries use is the oldest glibc they run on.
GLIBC=$(objdump -T "$STAGE"/usr/bin/* "$STAGE"/usr/libexec/purge/* 2>/dev/null |
  grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' | sort -uV | tail -1)
# The project page: the release repo, else the git remote on GitHub.
REPO=${PURGE_UPDATE_REPO:-$(git remote get-url origin 2>/dev/null |
  sed -nE 's#^(git@github\.com:|https://github\.com/)([^/]+/[^/]+)/?$#\2#p' | sed 's#\.git$##')}
HOMEPAGE=""
[ -n "$REPO" ] && HOMEPAGE="Homepage: https://github.com/$REPO"
{
  cat <<CTRL
Package: purge
Version: $VERSION
Architecture: $ARCH
Maintainer: Purge for Linux contributors
Installed-Size: $SIZE
Depends: libc6 (>= ${GLIBC:-2.34}), libgtk-4-1 (>= 4.18), libadwaita-1-0 (>= 1.8), pkexec | policykit-1, curl
Recommends: python3-nautilus, gnome-shell-extension-appindicator
Section: utils
Priority: optional
CTRL
  [ -n "$HOMEPAGE" ] && echo "$HOMEPAGE"
  cat <<CTRL
Description: Free up your computer. Safely.
 Clears caches and junk, finds large files and duplicates, and uninstalls
 apps with their leftovers. Files go to the Trash by default.
CTRL
} > "$STAGE/DEBIAN/control"
DEB="$OUT_DIR/purge_${VERSION}_${ARCH}.deb"
dpkg-deb --root-owner-group -Zxz --build "$STAGE" "$DEB"
if [ -n "${PURGE_SIGNING_KEY:-}" ]; then
  "$ROOT/target/release/purge-cli" sign "$PURGE_SIGNING_KEY" "$DEB" > "$DEB.sig"
fi
echo "built $DEB"
