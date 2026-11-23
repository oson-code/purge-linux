#!/bin/sh
# Compile po/*.po into target/locale/<lang>/LC_MESSAGES/purge.mo
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
for po in "$ROOT"/po/*.po; do
  [ -f "$po" ] || continue
  lang=$(basename "$po" .po)
  mkdir -p "$ROOT/target/locale/$lang/LC_MESSAGES"
  msgfmt -o "$ROOT/target/locale/$lang/LC_MESSAGES/purge.mo" "$po"
done
