#!/bin/sh
# Build the .deb and the .tar.gz for another CPU, such as arm64 on an x86_64
# machine, in an Ubuntu 26.04 container that QEMU emulates:
#   ./scripts/build-in-docker.sh arm64
# It builds the committed tree at REF (default HEAD) into OUT_DIR (default
# target/). PURGE_UPDATE_REPO and PURGE_UPDATE_PUBKEY are passed in; the .deb
# is signed afterwards, on this machine, with PURGE_SIGNING_KEY, so the secret
# key never enters the container.
#
# Emulation is slow: a first build can take an hour. The first run registers
# QEMU with the kernel (a privileged container; it lasts until reboot).
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
ARCH=${1:-}
case "$ARCH" in
  arm64) PLATFORM=linux/arm64 ;;
  amd64) PLATFORM=linux/amd64 ;;
  *)
    echo "usage: $0 arm64|amd64" >&2
    exit 2
    ;;
esac
REF=${REF:-HEAD}
OUT_DIR=${OUT_DIR:-target}
mkdir -p "$OUT_DIR"
OUT_DIR=$(cd "$OUT_DIR" && pwd)
IMAGE="purge-build:$ARCH"
VERSION=$(git show "$REF:Cargo.toml" | sed -n 's/^version = "\(.*\)"/\1/p' | head -1)

if ! docker run --rm --platform "$PLATFORM" ubuntu:26.04 true >/dev/null 2>&1; then
  echo "Registering QEMU emulation for $ARCH"
  docker run --privileged --rm tonistiigi/binfmt --install "$ARCH"
fi

docker build --platform "$PLATFORM" -t "$IMAGE" - <<'DOCKERFILE'
FROM ubuntu:26.04
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      build-essential pkg-config curl ca-certificates libgtk-4-dev libadwaita-1-dev \
      gettext dpkg-dev binutils \
 && rm -rf /var/lib/apt/lists/*
RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
ENV PATH=/root/.cargo/bin:$PATH
DOCKERFILE

SRC=$(mktemp -d)
trap 'rm -rf "$SRC"' EXIT
git archive --format=tar -o "$SRC/src.tar" "$REF"
# Same file times in the tarball as a native build of the same commit.
EPOCH=${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct "$REF")}

# Empty variables would switch updates on with nothing to check.
[ -n "${PURGE_UPDATE_REPO:-}" ] || unset PURGE_UPDATE_REPO
[ -n "${PURGE_UPDATE_PUBKEY:-}" ] || unset PURGE_UPDATE_PUBKEY

# -e NAME without a value passes the variable only when it is set here.
docker run --rm --platform "$PLATFORM" \
  -v "$SRC/src.tar:/in/src.tar:ro" \
  -v "$OUT_DIR:/out" \
  -v "purge-build-cargo-$ARCH:/root/.cargo/registry" \
  -e PURGE_UPDATE_REPO -e PURGE_UPDATE_PUBKEY \
  -e SOURCE_DATE_EPOCH="$EPOCH" -e HOST_IDS="$(id -u):$(id -g)" \
  "$IMAGE" sh -euc '
    mkdir /build && tar -xf /in/src.tar -C /build && cd /build
    trap "chown -R \"\$HOST_IDS\" /out" EXIT
    OUT_DIR=/out ./scripts/build-deb.sh
    OUT_DIR=/out ./scripts/build-tarball.sh
    /build/target/release/purge-cli --version | head -1
  '

DEB="$OUT_DIR/purge_${VERSION}_${ARCH}.deb"
if [ -n "${PURGE_SIGNING_KEY:-}" ]; then
  [ -x "$ROOT/target/release/purge-cli" ] || cargo build --release -p purge-cli
  "$ROOT/target/release/purge-cli" sign "$PURGE_SIGNING_KEY" "$DEB" > "$DEB.sig"
  echo "signed $DEB"
fi
