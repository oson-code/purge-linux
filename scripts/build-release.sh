#!/bin/sh
# Build everything a GitHub release carries into dist/: the .deb (and its
# .sig when PURGE_SIGNING_KEY is set), the prebuilt .tar.gz, and SHA256SUMS.
#
# For in-app updates, build with PURGE_UPDATE_REPO=owner/repo and
# PURGE_UPDATE_PUBKEY=<hex>, and sign with PURGE_SIGNING_KEY=<secret key file>.
# PURGE_EXTRA_ARCHES="arm64" also builds those CPUs in an emulated container
# (scripts/build-in-docker.sh).
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
# An empty variable would still switch updates on, with nothing to check.
[ -n "${PURGE_UPDATE_REPO:-}" ] || unset PURGE_UPDATE_REPO
[ -n "${PURGE_UPDATE_PUBKEY:-}" ] || unset PURGE_UPDATE_PUBKEY
[ -n "${PURGE_SIGNING_KEY:-}" ] || unset PURGE_SIGNING_KEY
export OUT_DIR="$ROOT/dist"
rm -rf "$OUT_DIR"
mkdir -p "$OUT_DIR"
"$ROOT/scripts/build-deb.sh"
"$ROOT/scripts/build-tarball.sh"
for arch in ${PURGE_EXTRA_ARCHES:-}; do
  "$ROOT/scripts/build-in-docker.sh" "$arch"
done
(cd "$OUT_DIR" && sha256sum -- * > SHA256SUMS)
echo
ls -l "$OUT_DIR"
