---
id: "077-service-image-base-without-openssl"
title: "The service image's base carries no OpenSSL (amends 010, 031, 042 and 060)"
status: approved
implementation: complete
created: "2026-12-09"
summary: >
  A proposal to move the `rustev-serve` image off `distroless/cc-debian13`,
  whose OpenSSL, compiler runtime and compression libraries the binary never
  loads but whose findings make up most of the 73 image exceptions spec 060
  3.2 now carries, to a base that holds only what the binary needs. Measured
  on 2026-12-09 with grype 0.120.1: a static musl build on
  `distroless/static-debian13` has no finding at all, so every exception is
  removed; a glibc build on `distroless/base-nossl-debian13` keeps 10 `libc6`
  findings. The owner chooses the variant before anything is built.
amends:
  - "010-integrations"
  - "031-public-api-and-release-family"
  - "042-decision-service-and-remote-seams"
  - "060-the-service-image-in-the-release"
extends:
  # The Dockerfile's runtime stage and the image's tests.
  - { spec: "010-integrations", unit: { kind: directory, path: "integrations/rustev-serve/" }, nature: amending }
  # image-exceptions.json loses the entries the new base no longer needs.
  - { spec: "031-public-api-and-release-family", unit: { kind: directory, path: "tools/rustev-release/" }, nature: amending }
depends_on:
  - "010-integrations"
  - "031-public-api-and-release-family"
  - "042-decision-service-and-remote-seams"
  - "060-the-service-image-in-the-release"
references:
  - { unit: { kind: file, path: "docs/decisions/00-founding-decisions.md" }, role: context }
obligations:
  - id: "R-1"
    kind: requirement
    text: "The image's runtime base holds no OpenSSL, compiler runtime or compression library the binary does not load, and the binary's dynamic needs are met by the base or are none."
    anchor: "3-1-the-base"
  - id: "R-2"
    kind: requirement
    text: "Every image exception the new base no longer matches is removed in the same change, so the image scan passes with no unused exception."
    anchor: "3-2-the-exceptions"
  - id: "I-1"
    kind: invariant
    text: "No check of 042 or 060 is removed or weakened: the image is still scanned, built twice and compared, and every remaining finding needs an unexpired owner exception."
    anchor: "3-2-the-exceptions"
---

# 077: The service image's base carries no OpenSSL (amends 010, 031, 042 and 060)

Ratified by the owner on 2026-12-10: variant (S) (decision 1), with the
measurement of decision 2 recorded in section 6. Implemented on
2026-12-11 (see the implementation record); a release dry run met the
acceptance on 2026-12-11.

## 1. Purpose

`rustev-serve` links only `libgcc_s`, `libm` and `libc` (`DT_NEEDED`,
re-read on 2026-12-09 from the image of release dry run 48171734067 on both
platforms); it imports no `dlopen`, and its TLS is rustls over a statically
linked aws-lc. Its base, `gcr.io/distroless/cc-debian13:nonroot`, also ships
`libssl3t64`, `libstdc++6`, `libgomp1`, `zlib1g` and `libzstd1`. Their
findings are accepted one round at a time as not reached (A-79, A-80, A-82,
A-95, A-96): `image-exceptions.json` holds 73 entries, and each grype
database update can stop a release until another round is accepted.

## 2. Measurements (2026-12-09, grype 0.120.1, `linux/amd64`; `linux/arm64` gave the same counts)

| Base | Digest | Findings | Packages with findings |
|---|---|---|---|
| `cc-debian13:nonroot`, pinned today | `08476c24...` | 78 | libc6, libssl3t64, gcc-14-base, libgcc-s1, libgomp1, libstdc++6, zlib1g |
| `cc-debian13:nonroot`, newest | `14722696...` | 40 | libc6 10, gcc-14-base 7, libgcc-s1 7, libgomp1 7, libstdc++6 7, libssl3t64 2 |
| `base-nossl-debian13:nonroot` | `a6d287ec...` | 10 | libc6 only |
| `static-debian13:nonroot` | `8ce6dd87...` | 0 | none |

The 73 committed exceptions by package: libc6 28, libssl3t64 14,
gcc-14-base 7, libgcc-s1 7, libgomp1 7, libstdc++6 7, zlib1g 2, libzstd1 1.

- **Static musl on `static-debian13`** removes all 73 and needs none. The
  binary must be built for `*-unknown-linux-musl` and linked statically;
  the release already builds the CLI for `linux-x64-musl` and
  `linux-arm64-musl`.
- **glibc on `base-nossl-debian13`** removes 63 and keeps 10 `libc6`
  findings (7 already accepted, 3 new on 2026-12-09). That base has no
  `libgcc_s.so.1`, which the binary needs, so the build must link
  `libgcc` statically; copying the library in would hide it from the scan.
- **Only moving the `cc-debian13` digest** leaves 37 exceptions and still
  needs the 3 new `libc6` rows.

## 3. Requirements (for the chosen variant)

### 3.1 The base

1. The runtime stage of `integrations/rustev-serve/image/Dockerfile` names
   the chosen base by digest; the build stage produces a binary whose
   dynamic needs that base meets (none, for static musl).
2. `tests/image.rs` checks the base and, for static musl, that the binary
   has no `DT_NEEDED` entry and no interpreter.
3. The image is still built twice and compared (031 3.9.3), and its SBOMs
   are still published (060 3.4.1).
4. The musl build of `rustev-serve` uses mimalloc as its global
   allocator (decision 2; section 6 measured musl's own allocator 80
   percent slower at 8 or more concurrent decisions). The glibc builds
   and every other binary keep the system allocator.

### 3.2 The exceptions

1. The same change removes every exception the new base does not match,
   and `release image-scan` over that day's scans passes with every
   finding covered and every exception used.
2. Each remaining finding keeps its owner row; a new one needs a new row.

## 4. Out of scope

- The CLI archives and Node addons, which do not use this base.
- A different scanner or database.

## 5. Observable negative cases

| Case | Expected |
|---|---|
| The runtime base is named by tag without a digest | `tests/image.rs` fails. |
| A static-musl binary has a `DT_NEEDED` entry | `tests/image.rs` fails. |
| An exception the new base does not match is left in place | `image-scan` fails naming it. |

## 6. Measurement (2026-12-10, decision 2)

Source `c3baba6a`, rustc 1.100.1, release profile, built in the
`rust:1.100.1-bookworm` builder for glibc and in `rust:1.100.1-alpine3.22`
(musl 1.2.5, the musl builder of `artifacts.sh`) with
`-C target-feature=+crt-static` for musl; both musl binaries have no
dynamic section. Docker Desktop on Apple silicon, native `linux/arm64`;
every variant ran in the same `debian:13-slim` container with the same
three CPUs and 6 GiB, the client on three other CPUs. The server is the
`rustev-serve` main path (`Service::new` and `transport::listen` on a
Unix socket) with an in-process sink in place of the remote HTTP sink;
the client registers an exact-only plan once, then sends decisions with a
unique `decision_id` each (window filter, count, extremum and timestamp
difference over 40 events, three rules), closed loop over HTTP/1.1
keep-alive. Each cell: five runs, fresh server, 5 s warm-up, 20 s
measured, variants interleaved; medians, every request 200.

| Concurrency | glibc rps / p99 ms | musl rps / p99 ms | musl + mimalloc rps / p99 ms |
|---|---|---|---|
| 1 | 493 / 2.72 | 452 (-8.5%) / 2.77 (+1.8%) | 868 (+75.9%) / 1.77 (-35.0%) |
| 8 | 1052 / 20.66 | 208 (-80.2%) / 61.74 (+198.8%) | 1254 (+19.2%) / 15.67 (-24.2%) |
| 32 | 1002 / 79.67 | 206 (-79.5%) / 279.35 (+250.6%) | 1185 (+18.2%) / 85.73 (+7.6%) |

musl's own allocator misses the bound at 8 and 32 (and, in an earlier
campaign, narrowly at 1); with mimalloc 0.1.52 every cell is within it.
Peak memory in these runs is not comparable: every decision is retained
for the 60 s idempotency window, so it grew with decisions served, and
the variants served different numbers. A second campaign held both at
the same fixed rate (open loop, 32 connections, 10 s warm-up and 170 s
measured, three runs each, the same decisions served by every variant),
with resident memory read from `/proc` every second and steady state
taken as the median of the last 60 s:

| Rate | glibc MiB | musl + mimalloc MiB | with `MIMALLOC_PURGE_DELAY=0` MiB |
|---|---|---|---|
| 200/s | 54.9 | 51.7 (-5.8%) | 48.7 (-11.4%) |
| 400/s | 78.9 | 79.2 (+0.4%) | 74.6 (-5.4%) |
| 600/s | 98.1 | 103.7 (+5.8%) | 99.5 (+1.5%) |

At equal work mimalloc's memory is within 6 percent of glibc's, and
every variant levels off once the retention window is full. glibc fell
behind the schedule at 600/s (p99 about 9 s) and in one of three runs at
400/s; musl with mimalloc kept to it. Not measured: `linux/amd64`, TLS over TCP, the remote
sink path and the released binary under load; the implementation's
release dry run builds both platforms.

## Acceptance

- A release dry run builds the image twice per platform and the builds
  compare equal; `image checks` passes with the reduced exceptions file.
- `make gate` passes.

## Implementation record

**Increment 1, 2026-12-11 (3.1, 3.2).** The dependency came first, alone
(policy isolation): `rustev-serve` takes `mimalloc = "=0.1.52"` under
`[target.'cfg(target_env = "musl")'.dependencies]`, so no other target
builds it. Then:

- 3.1.4: `src/main.rs` sets `mimalloc::MiMalloc` as the global allocator
  under `#[cfg(target_env = "musl")]`; glibc, macOS and Windows builds and
  every other binary keep the system allocator.
- 3.1.1: the Dockerfile's runtime base is
  `gcr.io/distroless/static-debian13:nonroot` at index
  `sha256:8ce6dd87e9823c5b48dcfb2c8604714ccb351ce59607327bcc4957448da279b5`,
  re-resolved on 2026-12-11 (the digest section 2 measured). The builder
  stays spec 075's glibc image, so 075's checks (`builder_images`, the
  builder row of `tests/image.rs`) hold unchanged: it installs Debian's
  `musl-tools`, `musl-dev` and `musl`, the C compiler for the crates
  that compile C (among them `libmimalloc-sys`, `ring` and
  `aws-lc-sys`), each pinned to `1.2.3-1`: the package index is fetched
  live, so a newer version fails the build rather than entering the
  binary, and `tests/image.rs` requires every installed package to carry
  a version. It adds the platform's
  `$(uname -m)-unknown-linux-musl` target with `rustup` at the pinned
  toolchain, and builds with `RUSTFLAGS='-C target-feature=+crt-static'`.
- 3.1.2: `tests/image.rs` requires the `static-debian13:nonroot` prefix,
  the binding record's index (spec 010's row, amended) and that build;
  `the_image_binary_is_static` reads a 64-bit ELF file's program headers
  and dynamic section and fails on a `PT_INTERP` or a `DT_NEEDED` entry,
  with synthetic files for both cases. `image/check.sh` copies the binary
  out of each built image and runs that test on it through
  `RUSTEV_SERVE_IMAGE_BINARY`, and fails if the test did not run, so the
  release's image jobs check every platform's binary (`check.sh` now needs
  `cargo`, which the release runners have). Without the
  variable (an ordinary `cargo test`) the test has no binary to read.
- 3.2.1: `image-exceptions.json` is empty; spec 060's record says why.
- 3.1.3: release.yml is unchanged: the image is still built twice per
  platform and compared, given SBOMs and scanned.

Local evidence (Apple silicon, `linux/arm64`): `docker buildx build` of
the image passed `image/check.sh`; the binary is statically linked with
mimalloc in it; the same test failed on bookworm's dynamically linked
`/usr/bin/ls` naming its interpreter; and grype 0.120.1 with the
database built 2026-12-11 found nothing. `linux/amd64`, the twice-built
comparison and `image checks` are the release dry run's.

**Increment 1b, 2026-12-11 (3.1.3; spec 031 3.9.3, reproducibility).** The first release
dry run at `19b1b42a` (`release.yml` run 48898887711) built the image twice
per platform and `image checks` failed: on both platforms the two builds
differed. Their binaries differed in 21 bytes: the build time mimalloc's C
source embeds through `__DATE__` and `__TIME__` ("built on Dec 11 2026,
23:35:33" against ":32") and the GNU build ID that follows from it. The
release passes the commit's source date as `--build-arg SOURCE_DATE_EPOCH`,
but a build argument reaches a `RUN` only after an `ARG` declares it, and
the Dockerfile declared none, so GCC used the wall clock. The CLI's musl
build gets the variable through `docker run -e` and was not affected. The
build stage now declares `ARG SOURCE_DATE_EPOCH` before the build, and
`builder_passes_the_source_date_to_the_build` in `tests/image.rs` requires
it (it fails with the line removed). In the pinned builder, Debian's
`musl-gcc` gives `__DATE__ __TIME__` of the epoch once the `ARG` is there
and the variable is unset without it.

**2026-12-11, release dry run (Acceptance).** `release.yml` run 48908527352 (`workflow_dispatch`, a dry run) at `89dba390`,
the first after increment 1b, passed. Each platform's image was built
twice on its own runners and the two archives compared equal
(`linux/amd64` `f52b894d...`, `linux/arm64` `76484007...`; index
`sha256:8d000a5f...`); `image/check.sh` passed on all four builds, the
static-binary test included; `image checks` passed with the empty
exceptions file, grype 0.120.1 finding nothing on either platform. A
local rescan of the pinned base the same day, database built
2026-12-11T06:24Z, also found nothing. Every Acceptance item is met;
`implementation` stays `in-progress` until the first release tag's run,
when the move to `complete` takes the owner's signature.

**Complete, 2026-12-12: the `v0.8.1` release run.** The signed tag
`v0.8.1` on `main` commit `b46e4afd` (#634) started `release.yml` run
49001096617, the first release with the static musl image on
`distroless/static-debian13`. Each platform's image was built twice on
its own runners and the archives compared equal (`linux/amd64`
`bb1e0da5...`, `linux/arm64` `7f7793d2...`); `image checks` passed with
the empty exceptions file, grype 0.120.1 reporting 0 matches on either
platform (`image-evidence`), after a pre-tag rescan the same day also
found nothing (spec 058's record). The image was published as
`ghcr.io/statecrafting/rustev-serve@sha256:eaf531b2...` with its
provenance and SBOM attestations. The run's `qualify` image step failed
on the two glibc platforms because the harness ran `check.sh`, which
since 3.1.2 runs `cargo test`, outside the release tree (spec 060's
record, 2026-12-12, #635); the image was not at fault, and `qualify.yml`
run 49020555262 (harness from `main`, 056 3.5) recorded `v0.8.1`
`qualified` on all seven platforms and attached its `qualification-`
assets, requalifying it with the corrected harness, `check.sh`
(the static-binary test included) passing on the published image for
both platforms. This closes the spec.

**2026-12-27, test only (no claim of this spec changes).** Rules no test
held are now tested. The service's allocator is mimalloc in the musl build
and in no other (3.1.4), read from its source and manifest.

## Owner decisions (2026-12-10)

1. **Variant: (S), static musl on `static-debian13`.** Sections 3 to 5
   apply to it; (G) and (D) are not pursued.
2. **The acceptable difference: 10 percent, measured before
   ratification.** Under the same load on the same host, the static musl
   service's throughput and its p99 latency are each within 10 percent of
   the glibc service built from the same commit. If musl's allocator
   misses the bound, the musl target uses mimalloc as its global allocator
   and the measurement is repeated. The result is recorded here before
   the owner ratifies. Recorded in section 6: musl's allocator misses,
   mimalloc meets the bound, so 3.1.4 requires it.

The question as it was put:

1. **Variant.** (S) static musl on `static-debian13`: no findings, no
   exceptions, a musl build of the service (allocator and performance to
   be measured before ratification against today's glibc service under
   the same load; 042 states no latency bound, so the owner sets the
   acceptable difference). (G) glibc on `base-nossl-debian13` with
   `libgcc` linked statically: 10 `libc6` findings remain. (D) keep
   `cc-debian13` and move its digest only. Recommended: (S), if that
   measurement shows no difference the owner considers material.
