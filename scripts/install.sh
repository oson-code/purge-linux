#!/bin/sh
# Install Purge system-wide from a release build: ./scripts/install.sh [DESTDIR]
# The .deb build uses this with a staging DESTDIR.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
DEST=${1:-}
T=$ROOT/target/release
install -Dm755 "$T/purge" "$DEST/usr/bin/purge"
install -Dm755 "$T/purge-cli" "$DEST/usr/bin/purge-cli"
install -Dm755 "$T/purge-watch" "$DEST/usr/bin/purge-watch"
install -Dm755 "$T/purge-helper" "$DEST/usr/libexec/purge/purge-helper"
install -Dm644 "$ROOT/data/io.github.PurgeLinux.desktop" "$DEST/usr/share/applications/io.github.PurgeLinux.desktop"
install -Dm644 "$ROOT/data/io.github.PurgeLinux.metainfo.xml" "$DEST/usr/share/metainfo/io.github.PurgeLinux.metainfo.xml"
install -Dm644 "$ROOT/data/io.github.PurgeLinux.policy" "$DEST/usr/share/polkit-1/actions/io.github.PurgeLinux.policy"
install -Dm644 "$ROOT/data/io.github.PurgeLinux.search-provider.ini" "$DEST/usr/share/gnome-shell/search-providers/io.github.PurgeLinux.search-provider.ini"
install -Dm644 "$ROOT/data/io.github.PurgeLinux.service" "$DEST/usr/share/dbus-1/services/io.github.PurgeLinux.service"
install -Dm644 "$ROOT/data/icons/hicolor/scalable/apps/io.github.PurgeLinux.svg" "$DEST/usr/share/icons/hicolor/scalable/apps/io.github.PurgeLinux.svg"
install -Dm644 "$ROOT/data/icons/hicolor/symbolic/apps/io.github.PurgeLinux-symbolic.svg" "$DEST/usr/share/icons/hicolor/symbolic/apps/io.github.PurgeLinux-symbolic.svg"
install -Dm644 "$ROOT/data/fonts/OnestText.ttf" "$DEST/usr/share/purge/fonts/OnestText.ttf"
install -Dm644 "$ROOT/data/fonts/Onest-OFL.txt" "$DEST/usr/share/purge/fonts/Onest-OFL.txt"
install -Dm644 "$ROOT/LICENSE" "$DEST/usr/share/doc/purge/copyright"
for mo in "$ROOT"/target/locale/*/LC_MESSAGES/purge.mo; do
  [ -f "$mo" ] || continue
  lang=$(basename "$(dirname "$(dirname "$mo")")")
  install -Dm644 "$mo" "$DEST/usr/share/locale/$lang/LC_MESSAGES/purge.mo"
done
