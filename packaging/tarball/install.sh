#!/bin/sh
# Install Purge for Linux from this folder into /usr:  sudo ./install.sh
# Remove it again with:  sudo /usr/share/purge/uninstall.sh
# The admin helper and its polkit policy must live in /usr for pkexec to
# accept them, so the install goes there and needs root.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)

if [ "$(id -u)" -ne 0 ]; then
  echo "Run it as root: sudo $0" >&2
  exit 1
fi
if command -v dpkg-query >/dev/null 2>&1 &&
  dpkg-query -W -f='${Status}' purge 2>/dev/null | grep -q "install ok installed"; then
  echo "Purge is already installed from its .deb package." >&2
  echo "Update it with the new .deb, or remove it first: sudo apt remove purge" >&2
  exit 1
fi

# Say which libraries are missing before copying anything.
missing=$(ldd "$HERE/files/usr/bin/purge" 2>/dev/null | awk '/not found/ {print $1}' || true)
if [ -n "$missing" ]; then
  echo "These libraries are missing:" >&2
  echo "$missing" | sed 's/^/  /' >&2
  echo "Install GTK 4 (4.18 or newer) and libadwaita (1.8 or newer) from your distribution, then run this again." >&2
  exit 1
fi

# Every path in the manifest must be a plain path under /usr.
if grep -qvE '^/usr/[A-Za-z0-9._@+/-]+$' "$HERE/MANIFEST" || grep -q '/\.\./' "$HERE/MANIFEST"; then
  echo "The file list in this folder looks damaged. Download the archive again." >&2
  exit 1
fi

while IFS= read -r f; do
  src="$HERE/files$f"
  [ -f "$src" ] || continue
  mode=644
  [ -x "$src" ] && mode=755
  install -D -m "$mode" "$src" "$f"
done < "$HERE/MANIFEST"
install -D -m 755 "$HERE/uninstall.sh" /usr/share/purge/uninstall.sh
install -D -m 644 "$HERE/MANIFEST" /usr/share/purge/MANIFEST

command -v gtk-update-icon-cache >/dev/null 2>&1 &&
  gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || true
command -v update-desktop-database >/dev/null 2>&1 &&
  update-desktop-database -q /usr/share/applications || true

for tool in pkexec curl; do
  command -v "$tool" >/dev/null 2>&1 || echo "Note: $tool is not installed; some features need it." >&2
done
echo "Purge is installed. Open it from your apps, or run: purge"
echo "To remove it: sudo /usr/share/purge/uninstall.sh"
