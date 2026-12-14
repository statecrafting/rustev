---
id: "075-builder-images-follow-the-toolchain-pin"
title: "The Linux builder images follow the toolchain pin (amends 010, 027, 031 and 042)"
status: approved
implementation: complete
created: "2026-12-03"
summary: >
  An amendment of approved specs 010 (the `rustev-serve` binding record's
  base image row, which says the builder stays `rust:1.98.1-bookworm`),
  042 (its image record of 2026-11-03, which says the same), 027 (the
  build images of its `bindings` job) and 031 (the pinned base images of
  3.9.3, in `artifacts.sh`), which gain the rule below. The owner
  directed on 2026-11-29 that the family build with the newest stable
  Rust, and `rust-toolchain.toml` moved to 1.100.1 (#611), but the Linux
  builder images in `bindings.yml`, `artifacts.sh` and the service image's
  Dockerfile still name `rust:1.98.1`. This spec stops naming a Rust
  version for them: each is the official `rust` image whose version is the
  `channel` of `rust-toolchain.toml`, on the same distribution as today
  (Debian bookworm, Alpine 3.22), pinned by index digest. A test fails
  when an image and the pin disagree, and each container build refuses an
  image whose own `RUST_VERSION` is not the pin, so a later move of the
  pin carries the images with it and needs no amendment. The
  distributions, the runtime base and the MSRV are unchanged.
amends:
  - "010-integrations"
  - "027-node-and-wasm-bindings"
  - "031-public-api-and-release-family"
  - "042-decision-service-and-remote-seams"
extends:
  # The Dockerfile's builder stage and tests/image.rs.
  - { spec: "010-integrations", unit: { kind: directory, path: "integrations/rustev-serve/" }, nature: amending }
  # artifacts.sh's images and its in-container check (amending); the new
  # test `builder_images` is an addition to the same unit.
  - { spec: "031-public-api-and-release-family", unit: { kind: directory, path: "tools/rustev-release/" }, nature: amending }
  # Adds 075 to `make verify` once implemented.
  - { spec: "001-boundaries-and-authority", unit: { kind: file, path: "Makefile" }, nature: additive }
  # 075's place in the acceptance partition.
  - { spec: "001-boundaries-and-authority", unit: { kind: directory, path: "scripts/acceptance/" }, nature: additive }
depends_on:
  - "010-integrations"
  - "027-node-and-wasm-bindings"
  - "031-public-api-and-release-family"
  - "042-decision-service-and-remote-seams"
  - "060-the-service-image-in-the-release"
references:
  - { unit: { kind: file, path: "docs/decisions/00-founding-decisions.md" }, role: context }
obligations:
  - id: "R-1"
    kind: requirement
    text: "Every Linux builder image named in `.github/workflows/bindings.yml`, `tools/rustev-release/artifacts.sh` and `integrations/rustev-serve/image/Dockerfile` is `rust:<channel>-bookworm` (glibc) or `rust:<channel>-alpine3.22` (musl) pinned by `@sha256:` index digest, where `<channel>` is the `channel` of `rust-toolchain.toml`; the three files name one glibc image and one musl image, and a committed test fails otherwise."
    anchor: "3-1-the-rule"
  - id: "R-2"
    kind: requirement
    text: "Each container build in `bindings.yml` and `artifacts.sh` fails before compiling when the image's `RUST_VERSION` differs from the `channel` of the checked-out `rust-toolchain.toml`."
    anchor: "3-2-the-checks"
  - id: "I-1"
    kind: invariant
    text: "`rust-toolchain.toml` names a full `X.Y.Z` release, never a moving channel, and no builder image is referenced by tag alone."
    anchor: "3-1-the-rule"
---

# 075: The Linux builder images follow the toolchain pin (amends 010, 027, 031 and 042)

Approved; implemented except for the release dry run (see the
implementation record). The record paragraphs of specs 010 and 042 that this spec changes are
edited by the implementing change, as #502 edited them for spec 060
decision 2. The texts of specs 027 and 031 are not edited.

## 1. Purpose

On 2026-11-29 the owner directed that every repository of the family
build with the newest stable Rust. #609 made the source pass under
1.100.1 and #611 moved `rust-toolchain.toml` to it. #611 left three files
alone, saying they need the owner:

| File | Image today |
|---|---|
| `.github/workflows/bindings.yml` (spec 027's job) | `rust:1.98.1-bookworm` and `rust:1.98.1-alpine3.22`, by digest |
| `tools/rustev-release/artifacts.sh` (spec 031) | the same two |
| `integrations/rustev-serve/image/Dockerfile` (spec 042 3.16) | `rust:1.98.1-bookworm`, by digest |

They need the owner because two approved specs name the version: spec
010's binding record row "042 2.2: base image" ends "The builder stays
`rust:1.98.1-bookworm`", and spec 042's record "Image base moved to
Debian 13 (2026-11-03)" says the same.

The images do not decide the compiler. Each build mounts or copies the
repository, so rustup inside the container reads `rust-toolchain.toml`
and installs the pinned toolchain; since #611 every container build
downloads 1.100.1 into a 1.98.1 image (merge queue run 46857085900,
`native linux-x64-gnu`: the 1.98.1 image is pulled, then "the missing
active toolchain `1.100.1-x86_64-unknown-linux-gnu` has been
auto-installed", twice in one job). The image's version is therefore a
second number that says nothing true about the build, costs a toolchain
download in each container, and that an approved spec has to be amended
to move. This spec removes the second number. With the image at the pin,
rustup adds at most the components the pin lists and the image lacks.

## 2. Territory

The Rust version of the Linux builder images in the three files above,
and what four approved specs say about them:

- Specs 010 and 042 name the version; their statements change (3.1.5).
- Spec 027 says of its `bindings` job only that "Build images are pinned
  by digest", and spec 031 3.9.3 only that the two builds of each
  artifact use base images pinned by digest. Both gain the rule of 3.1
  and the comparison of 3.2.2; neither text is edited.

`.github/workflows/bindings.yml` is spec 027's by its text (increment 7,
fourth change), but no spec claims a workflow file as an authority unit
in this corpus (spec 001's record of 2026-10-24), so this spec has no
unit to extend for it: the `amends` edge to 027 carries that change, and
the change needs the owner's review-exception approval that every
workflow edit needs. The other two files are in the units this spec
extends. Nothing else is in scope: see section 4.

## 3. Requirements

### 3.1 The rule

1. The pin is the `channel` of `rust-toolchain.toml`. It is a full
   release `X.Y.Z`, never `stable`, `beta`, `nightly` or `X.Y`.
2. The glibc builder image is the Docker Official Image
   `rust:<pin>-bookworm`; the musl builder image is
   `rust:<pin>-alpine3.22`. Each reference carries the `@sha256:` digest
   of the image index the registry served for that tag, so one reference
   serves `linux/amd64` and `linux/arm64`.
3. `bindings.yml`, `artifacts.sh` and the Dockerfile's builder stage name
   the same glibc reference, byte for byte; `bindings.yml` and
   `artifacts.sh` name the same musl reference. No builder image is
   referenced by tag alone.
4. A change that moves the pin moves the references in the same change,
   and records in its description the two index digests, the date they
   were resolved and the command that resolved them. It needs no spec
   amendment: the pin is moved deliberately, in its own change, on the
   owner's direction, and the images are a consequence of it.
5. Specs 010 and 042 no longer state a Rust version for the builder.
   The binding record row of 010 says the builder is the glibc image of
   this spec; 042's record says the same. Their statements about the
   distribution stand: a binary linked against bookworm's glibc 2.36 runs
   on trixie's glibc 2.41.

### 3.2 The checks

1. **Static, on every pull request.** A test of the `rustev-release`
   package, `builder_images`, reads `rust-toolchain.toml` and the three
   files and fails unless 3.1.1 to 3.1.3 hold: the pin has three numeric
   parts; every `rust:` image reference in the three files is one of the
   two forms with the pin as its version and a 64-digit lowercase digest;
   the glibc reference is identical in all three files and the musl
   reference in two; and each file names at least one reference, so a
   file that stops naming its image cannot pass by being empty. The
   failure names the file, the reference and the pin. `make code` runs
   it. `integrations/rustev-serve/tests/image.rs` keeps its check that
   the Dockerfile's builder is `artifacts.sh`'s glibc image.
2. **In the container, wherever one builds.** The official image sets
   `RUST_VERSION` to the release it carries. Each `docker run` build in
   `bindings.yml` and `artifacts.sh` first compares `RUST_VERSION` with
   the pin read from the mounted `rust-toolchain.toml`, and the
   Dockerfile's builder stage does the same before `cargo build`. A
   mismatch fails the step with both values. This is what the static
   check cannot see: a digest that belongs to another release under a
   correctly written tag.
3. Neither check contacts a registry. That a digest is the one the
   registry serves for its tag is established when the reference is
   written (3.1.4) and by the pull itself, which fails on an unknown
   digest.

### 3.3 The first move

The implementing change sets the references for the pin 1.100.1.
Resolved on 2026-12-03 with `docker buildx imagetools inspect`:

| Image | Index digest |
|---|---|
| `rust:1.100.1-bookworm` | `sha256:49b7b30d7c9511319995d1d5f6ad7a1859588064d6d8cb67dac487c548d71d86` |
| `rust:1.100.1-alpine3.22` | `sha256:419cec9d3164c20ff947f01dc63ac3f0c826d8dadb04946099353b05526ebfb5` |

The same command returned the digests the three files hold today for the
1.98.1 tags. The implementing change resolves both again and uses what
the registry serves on that day, recording the date.

## 4. Out of scope

- The distributions. Debian bookworm (glibc 2.36, the floor of spec
  027's glibc packages) and Alpine 3.22 (whose Node 22 tests the musl
  packages) change only by amending the specs that chose them.
- The service image's runtime base (spec 010's record, spec 060) and the
  image exceptions.
- `rust-version`, the consumer's floor, and the MSRV policy of spec 031
  3.6.7.
- The managed CI jobs, which install the pin through rustup on the
  runner and use no builder image.
- Committed evidence and dated records that name 1.98.1 as what was
  measured or run on their day: spec 011's qualification directory, and
  the records of specs 003, 004, 017, 021, 028, 031, 045, 047 and 056.
  They are history and stay as written.
- Any new authority. A builder image, its digest and these checks are
  build evidence only; none is an authorization an action executor
  accepts (spec 001).

## 5. Observable negative cases

| Case | Expected |
|---|---|
| `rust-toolchain.toml` moves and a file still names the old version | `builder_images` fails, naming the file, the reference and the pin. |
| A reference loses its digest, or names a tag such as `rust:1-bookworm` | `builder_images` fails. |
| The Dockerfile's builder differs from `artifacts.sh`'s glibc image | `builder_images` and `tests/image.rs` fail. |
| The pin is `stable` or `1.100` | `builder_images` fails. |
| A reference has the pin in its tag and the digest of another release | The container build fails at the `RUST_VERSION` comparison, before compiling. |
| A file names a distribution other than bookworm or alpine3.22 | `builder_images` fails; the distribution changes by amendment only. |

## Acceptance

- The three files name the two references of 3.1 for the pin on `main`.
- `builder_images` passes, and fails for each static case of section 5
  (shown by the test's own negative cases over altered copies of the
  inputs).
- Every container build performs the comparison of 3.2.2; the `bindings`
  job and a release dry run pass with the new images, the dry run's two
  builds per platform still comparing equal (spec 031 3.9.3).
- The record statements of specs 010 and 042 are amended as 3.1.5 says.
- `make gate` passes.

## Verification

Run by `make verify` (075 is in `VERIFIED_SPECS`, in CI's
`integrations-plans` acceptance group beside 031, whose release tooling
it amends). Both commands are offline.

```verify:cli
# 3.1, 3.2.1, section 5: the pin, the references and their agreement.
cargo test -p rustev-release --locked --test builder_images
# The Dockerfile's builder is artifacts.sh's glibc image, by digest.
cargo test -p rustev-serve --locked --test image
```

The container comparison of 3.2.2 runs in the `bindings` job on the
merge queue and in every release run; it is CI evidence, not declared
verification.

## Implementation record

**2026-12-03.** One change.

- The references (3.1, 3.3). `.github/workflows/bindings.yml` (four
  matrix legs), `tools/rustev-release/artifacts.sh` and the builder stage
  of `integrations/rustev-serve/image/Dockerfile` name
  `rust:1.100.1-bookworm@sha256:49b7b30d7c9511319995d1d5f6ad7a1859588064d6d8cb67dac487c548d71d86`
  and
  `rust:1.100.1-alpine3.22@sha256:419cec9d3164c20ff947f01dc63ac3f0c826d8dadb04946099353b05526ebfb5`,
  the index digests `docker buildx imagetools inspect` returned for the
  two tags on 2026-12-03, each index holding `linux/amd64` and
  `linux/arm64`.
- The static check (3.2.1). `tools/rustev-release/tests/builder_images.rs`
  judges the pin and the three files, and its negative cases run the
  same judgment over altered copies: a moved pin with a file left
  behind, a moving channel or a short version, a reference without its
  digest or by a moving tag, another distribution, files that disagree,
  a file that names no image, and a container build without its check.
- The container check (3.2.2). `tools/rustev-release/builder-check.sh`
  compares the image's `RUST_VERSION` with the `channel` of
  `rust-toolchain.toml`. The four container builds of `bindings.yml`,
  the one of `artifacts.sh` and the Dockerfile's builder stage run it
  before the first `cargo`; the Dockerfile runs it as its own `RUN`, so
  `tests/image.rs` still finds the build instruction unchanged. Run by
  hand in each new image it passes, and in the 1.98.1 bookworm image it
  fails with "this image carries Rust 1.98.1; rust-toolchain.toml pins
  1.100.1".
- The records (3.1.5). Spec 010's base image row and spec 042's image
  record no longer name a Rust version; each gained a paragraph dated
  2026-12-03.
- 075 is in `VERIFIED_SPECS` and in the `integrations-plans` group.

Open, so `implementation` is `in-progress`: the Acceptance item that
needs CI. The `bindings` job runs the container builds in the merge
queue, and a release dry run (`release.yml` by `workflow_dispatch`) has
not yet built the CLI, the addons and the service image twice with the
new images.

**2026-12-11, release dry run (Acceptance, CI evidence).** `release.yml` run 48908527352 (`workflow_dispatch`, a dry run) at `89dba390`
passed every build and check; the publication jobs were skipped, as a dry
run skips them. Its Linux CLI and addon builds ran in
`rust:1.100.1-bookworm@sha256:49b7b30d...` and
`rust:1.100.1-alpine3.22@sha256:419cec9d...`, and the service image's
builder stage in the same bookworm image, each passing `builder-check.sh`
(3.2.2) before its first `cargo`. Every artifact was built twice on
independent runners and compared equal: the 38 pairs of
`artifact-reproducibility.json` (CLI binaries and archives, addons, npm
tarballs) with no difference, the 13 `.crate` archives of
`crate-reproducibility.txt`, and each platform's image (`image checks`).
Every Acceptance item is now
met; `implementation` stays `in-progress` until the first release tag's
run, when the move to `complete` takes the owner's signature.

**Complete, 2026-12-12: the `v0.8.1` release run.** The signed tag
`v0.8.1` on `main` commit `b46e4afd` (#634) started `release.yml` run
49001096617, the first release tag's run with the new images. Its Linux
CLI and addon builds and the service image's builder stage ran in the
two pinned images, each passing `builder-check.sh` ("the image carries
the pinned Rust 1.100.1") before its first `cargo` (3.2.2). Every
artifact was built twice on independent runners and compared equal: the
38 pairs of `artifact-reproducibility.json` with no problem, the 13
`.crate` archives of `crate-reproducibility.txt`, and both image
platforms (`image checks`). The crates, npm packages, image and GitHub
release were published and `verify-release` passed. The run's
`qualify` stage failed on the image step of the two glibc platforms, a
harness defect unrelated to the builder images (spec 060's record,
2026-12-12, #635); `qualify.yml` run 49020555262 (harness from `main`, 056 3.5) recorded `v0.8.1`
`qualified` on all seven platforms and attached its `qualification-`
assets, requalifying it with the
corrected harness. Every Acceptance item is met in a release; this closes
the spec.

## Decisions at approval

2026-12-03. The choices the draft left open are settled as it
recommended:

1. **Follow the pin.** Naming `rust:1.100.1-bookworm` in specs 010 and
   042 would repeat this amendment at every toolchain move; following
   the pin makes the move one change (3.1).
2. **Bookworm and Alpine 3.22 are kept.** The official image is also
   published for trixie and Alpine 3.23; moving either raises the glibc
   floor or changes the Node the musl legs test with, and is a separate
   amendment of spec 027 (section 4).
3. **The `RUST_VERSION` comparison is required.** Without it the rule
   would be checked by the tag's text only (3.2.2).
