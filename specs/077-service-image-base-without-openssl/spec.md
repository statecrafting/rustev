---
id: "077-service-image-base-without-openssl"
title: "The service image's base carries no OpenSSL (amends 010, 031, 042 and 060)"
status: draft
implementation: pending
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

Draft: a proposal for the owner, and no claim about code. The owner chose
variant (S) on 2026-12-10 (decision 1); nothing is built until the
measurement of decision 2 is recorded and the owner ratifies the spec.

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

## Acceptance

- A release dry run builds the image twice per platform and the builds
  compare equal; `image checks` passes with the reduced exceptions file.
- `make gate` passes.

## Owner decisions (2026-12-10)

1. **Variant: (S), static musl on `static-debian13`.** Sections 3 to 5
   apply to it; (G) and (D) are not pursued.
2. **The acceptable difference: 10 percent, measured before
   ratification.** Under the same load on the same host, the static musl
   service's throughput and its p99 latency are each within 10 percent of
   the glibc service built from the same commit. If musl's allocator
   misses the bound, the musl target uses mimalloc as its global allocator
   and the measurement is repeated. The result is recorded here before
   the owner ratifies.

The question as it was put:

1. **Variant.** (S) static musl on `static-debian13`: no findings, no
   exceptions, a musl build of the service (allocator and performance to
   be measured before ratification against today's glibc service under
   the same load; 042 states no latency bound, so the owner sets the
   acceptable difference). (G) glibc on `base-nossl-debian13` with
   `libgcc` linked statically: 10 `libc6` findings remain. (D) keep
   `cc-debian13` and move its digest only. Recommended: (S), if that
   measurement shows no difference the owner considers material.
