#!/bin/sh
# Spec 075 3.2.2: run inside a Linux builder image, from the repository
# root, before anything compiles. The official `rust` image sets
# RUST_VERSION to the release it carries; it must be the `channel` of
# rust-toolchain.toml. The static test (tests/builder_images.rs) reads the
# tag's text; this reads what the pinned digest actually holds.
set -eu
pin=$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml)
test -n "$pin" || { echo 'builder-check: rust-toolchain.toml names no channel' >&2; exit 1; }
if [ "${RUST_VERSION:-}" != "$pin" ]; then
  echo "builder-check: this image carries Rust ${RUST_VERSION:-(RUST_VERSION is unset)}; rust-toolchain.toml pins $pin (spec 075 3.2.2)" >&2
  exit 1
fi
echo "builder-check: the image carries the pinned Rust $pin"
