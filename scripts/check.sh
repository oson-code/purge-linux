#!/bin/sh
# What CI runs: format, lints, tests, translations.
set -eu
cd "$(dirname "$0")/.."
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
for po in po/*.po; do msgfmt -c -o /dev/null "$po"; done
echo "all checks passed"
