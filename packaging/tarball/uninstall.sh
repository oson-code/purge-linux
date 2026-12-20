#!/bin/sh
# Remove a Purge for Linux install made with the archive's install.sh:
#   sudo /usr/share/purge/uninstall.sh
# Only the files listed in /usr/share/purge/MANIFEST are removed. Your
# settings and history in ~/.local/share/purge stay; delete that folder
# yourself if you want them gone too.
set -eu
MANIFEST=/usr/share/purge/MANIFEST

if [ "$(id -u)" -ne 0 ]; then
  echo "Run it as root: sudo $0" >&2
  exit 1
fi
if [ ! -f "$MANIFEST" ]; then
  echo "No archive install of Purge was found ($MANIFEST is missing)." >&2
  exit 1
fi

# The password-free rule, if it was added in Settings.
rm -f /etc/polkit-1/rules.d/49-purge-linux.rules

while IFS= read -r f; do
  case "$f" in
    /usr/*) ;;
    *) continue ;;
  esac
  case "$f" in
    */../*) continue ;;
  esac
  if [ -f "$f" ] || [ -L "$f" ]; then
    rm -f "$f"
  fi
done < "$MANIFEST"
rm -f "$MANIFEST" /usr/share/purge/uninstall.sh
for d in /usr/libexec/purge /usr/share/purge/fonts /usr/share/purge /usr/share/doc/purge; do
  rmdir "$d" 2>/dev/null || true
done

command -v gtk-update-icon-cache >/dev/null 2>&1 &&
  gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || true
command -v update-desktop-database >/dev/null 2>&1 &&
  update-desktop-database -q /usr/share/applications || true
echo "Purge is removed."
