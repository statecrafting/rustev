# The rustev-serve image (spec 042 3.16). Build from the repository root:
#   docker buildx build --platform linux/amd64,linux/arm64 \
#     -f integrations/rustev-serve/image/Dockerfile .
# Building, reproducibility, SBOM, signature, provenance, scanning and
# publication are spec 031's; this file defines the image only.
# Both bases are pinned by digest: the builder is the toolchain image spec
# 031's artifacts.sh builds the Linux gnu CLI with, and the runtime is the
# base of spec 010's rustev-serve binding record.
# The builder follows rust-toolchain.toml (spec 075): its version is the
# pinned channel, and builder-check.sh refuses an image that carries another.
# Spec 077: the binary is built for the platform's *-unknown-linux-musl
# target and linked statically (musl-tools supplies the C compiler for the
# crates that compile C), so the runtime base holds no library at all.
# The musl packages are pinned to exact Debian versions: the package index
# is fetched live, so a newer version fails the build instead of entering
# the binary unnoticed, and the pins move by an edit here.
# The build stage declares SOURCE_DATE_EPOCH so the release's --build-arg
# reaches the cargo build: C sources such as mimalloc's embed __DATE__ and
# __TIME__, which GCC takes from it, and without it the two builds of 031
# 3.9.3 differ by their wall-clock times.

FROM rust:1.100.1-bookworm@sha256:49b7b30d7c9511319995d1d5f6ad7a1859588064d6d8cb67dac487c548d71d86 AS build
WORKDIR /src
COPY . .
RUN sh tools/rustev-release/builder-check.sh
RUN apt-get update \
 && apt-get install -y --no-install-recommends musl-tools=1.2.3-1 musl-dev=1.2.3-1 musl=1.2.3-1 \
 && rm -rf /var/lib/apt/lists/*
ARG SOURCE_DATE_EPOCH
RUN target="$(uname -m)-unknown-linux-musl" \
 && rustup target add "$target" \
 && RUSTFLAGS='-C target-feature=+crt-static' cargo build -p rustev-serve --bin rustev-serve --locked --release --target "$target" \
 && install -D -m 0555 "target/$target/release/rustev-serve" /out/rustev-serve

FROM gcr.io/distroless/static-debian13:nonroot@sha256:8ce6dd87e9823c5b48dcfb2c8604714ccb351ce59607327bcc4957448da279b5
COPY --from=build --chown=0:0 /out/rustev-serve /usr/local/bin/rustev-serve
USER 65532:65532
ENTRYPOINT ["/usr/local/bin/rustev-serve", "--config", "/etc/rustev/serve.json"]
