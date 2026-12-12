---
id: "076-release-evidence-a-stranger-can-check"
title: "Release evidence a stranger can check (amends 021, 031 and 058)"
status: approved
implementation: complete
created: "2026-12-08"
summary: >
  An amendment of approved specs 021 (3.8, 3.9), 031 (3.9.3, 3.9.5,
  3.9.6) and 058 (3.2, 3.3, 3.4) that closes five of six gaps an
  assessment of 2026-12-08 found between what a release run checks and
  what a stranger holding only public data can check; the sixth, npm's
  `NPM_TOKEN` fallback, stays under 068 3.5 by the owner's decision of
  2026-12-09. The candidate evidence files the
  manifest names by digest become attested release assets; the
  cross-runner reproducibility results are bound into the manifest and
  published; the tag-signing `allowed_signers` record is published with
  each release and the verification documentation says where else the
  key can be confirmed; each `.crate` is packaged again immediately before
  its upload and must equal the attested file, or nothing is uploaded;
  and the manifest's `rustc` and `cargo` identities are checked against
  the ones that packaged the crates, with the verification documentation
  telling a verifier to rebuild with them. The manifest schema stays
  `rustev.release-manifest/2`.
amends:
  - "021-packaging-and-first-release"
  - "031-public-api-and-release-family"
  - "058-one-tagged-run-releases-the-family"
extends:
  # The manifest, its evidence, the asset check and the pre-upload check
  # (amending), and their tests (additive within the same unit).
  - { spec: "031-public-api-and-release-family", unit: { kind: directory, path: "tools/rustev-release/" }, nature: amending }
  # Adds 076 to `make verify` once implemented.
  - { spec: "001-boundaries-and-authority", unit: { kind: file, path: "Makefile" }, nature: additive }
  # 076's place in the acceptance partition.
  - { spec: "001-boundaries-and-authority", unit: { kind: directory, path: "scripts/acceptance/" }, nature: additive }
depends_on:
  - "021-packaging-and-first-release"
  - "031-public-api-and-release-family"
  - "058-one-tagged-run-releases-the-family"
  # 3.1 reads 068 3.5's conditions, unchanged.
  - "068-qualification-requires-npm-provenance"
references:
  - { unit: { kind: file, path: "docs/decisions/00-founding-decisions.md" }, role: context }
  - { unit: { kind: file, path: "README.md" }, role: context }
obligations:
  - id: "R-3"
    kind: requirement
    text: "Every file a release manifest names in `evidence` is a release asset with that SHA-256, is listed in `SHA256SUMS`, and has its own Sigstore bundle; `verify-assets` fails otherwise."
    anchor: "3-2-evidence-files-are-release-assets"
  - id: "R-4"
    kind: requirement
    text: "A manifest written from a run's artifacts names, in `evidence`, the cross-runner `.crate` comparison `crate-reproducibility.txt` and the cross-runner artifact comparison `artifact-reproducibility.json`, both from the `reproducibility` job, and is refused when either is missing."
    anchor: "3-3-the-cross-runner-result-is-bound"
  - id: "R-5"
    kind: requirement
    text: "Every release manifest names `allowed_signers`, byte-identical to the record `tag` verified the tag against, in `evidence`; it is therefore a release asset (R-3)."
    anchor: "3-4-the-signing-record-is-published"
  - id: "R-6"
    kind: requirement
    text: "Immediately before each crate upload, `publish-crates` packages the crate from the tagged checkout with `cargo package --locked --no-verify -p <name>` and uploads nothing when the result's SHA-256 differs from the manifest's; the after-upload index check of 058 3.3.1 is unchanged."
    anchor: "3-5-a-crate-is-compared-before-its-upload"
  - id: "R-7"
    kind: requirement
    text: "The candidate evidence records `rustc -vV` and `cargo -vV` of each packaging run in `toolchain.txt`, and a manifest is refused when its `toolchain.rustc` or `toolchain.cargo` differs from those records."
    anchor: "3-6-the-toolchain-a-verifier-rebuilds-with"
  - id: "R-8"
    kind: requirement
    text: "The repository's verification documentation names the steps of 3.7, the exact toolchain to rebuild with, and what each step does and does not prove."
    anchor: "3-7-verification-documentation"
  - id: "I-1"
    kind: invariant
    text: "No check of specs 021, 031, 058 or 068 is removed or weakened, and 068 3.5 is unchanged; each requirement here adds a check or a published file."
    anchor: "2-territory"
---

# 076: Release evidence a stranger can check (amends 021, 031 and 058)

Approved by the owner on 2026-12-09.

## 1. Purpose

The owner reads rustev as the reference that the family's other
repositories are measured against. An assessment on 2026-12-08 followed a
published crate, `rustev-contract` 0.8.0, from the registry back to its
tag using public data only, and found that the run checks more than a
stranger can. The rebuild itself held: `cargo package --locked
--no-verify` of `v0.8.0` on another host and architecture gave
`d0ad6b11...20b2`, the index `cksum`, the manifest's SHA-256 and the
attested subject. Six gaps were found; this spec closes 2 to 6, and gap 1
stays as 3.1 records:

| # | Gap observed | Where |
|---|---|---|
| 1 | `publish-npm` falls back to a stored publish token. In run 45679707038 (`v0.8.0`) the `NPM_TOKEN` secret was set and npm printed its token notice, so the fallback published 0.8.0. npm/cli#9969 is still open. | `release.yml` `publish-npm`; 058 3.3.2 (A-87) |
| 2 | The manifest names `compare.txt`, `archives.json`, `unpacked.txt`, `deny.txt`, `exceptions.txt` and `dependencies.json` by digest, but none of the 142 assets of `v0.8.0` is one of them. | 021 3.8; 058 3.2.4 |
| 3 | The manifest's `compare.txt` compares two packagings on one runner. The cross-runner comparisons gate the run but are bound into nothing, and `artifact-reproducibility.json` expires with the workflow artifact. | 058 3.2.2; 031 3.9.3 |
| 4 | The record `tag` verifies the signature against (`tools/rustev-release/allowed_signers`) is not a release asset. 021 3.8 already says the allowed-key record is a release artifact; no change since has removed that. | 021 3.8 |
| 5 | `cargo publish` packages each crate again. Its bytes are compared with the attested file only after the upload, which crates.io never reverses. | 058 3.3.1 |
| 6 | Cargo does not promise identical `.crate` bytes across its versions. The manifest's `toolchain` is read in the `manifest` job, not in the job that packaged the crates. | 021 3.8 |

## 2. Territory

This spec covers:

- the `publish-crates` step;
- the `manifest`, `reproducibility`, `github-release` and `verify-release` jobs of `.github/workflows/release.yml`;
- `rustev-release`'s `manifest`, `run-manifest` and `verify-assets`;
- `candidate.sh`;
- the verification section of `README.md`.

Every check that exists today stays (I-1). Each requirement here adds a
file, a comparison or a refusal.

Rules for the texts this amends:

- The texts of 021, 031 and 058 are not edited. Each gains a
  sentence in its implementation record when the change that implements
  this spec lands, as 075 did for 010 and 042.
- A-87 and 068 3.5 are unchanged (3.1).

No spec claims a workflow file as an authority unit in this corpus, so
the `amends` edge to 058 carries the `release.yml` changes. Each such
change needs the owner's review-exception approval, like every workflow
edit.

## 3. Requirements

### 3.1 npm publication is unchanged

Gap 1 is not closed here. The owner decided on 2026-12-09 (open
questions 2 and 3) to keep A-87's `NPM_TOKEN` fallback until 068 3.5's
two conditions hold: npm/cli#9969 closed as fixed, and one release
published through trusted publishing alone. The fallback gives up no
provenance: `npm publish --provenance` signs with the job's OIDC token on
either credential, and 058 3.5.2 fails a version without an attestation.
`publish-npm` tries the exchange first, and its log shows whether the
fallback was used, which is the signal 068 3.5 reads. No probe of npm's
undocumented exchange endpoint gates a release. The section number is
kept so that 3.2 to 3.7 keep theirs.

### 3.2 Evidence files are release assets

1. Every name in the manifest's `evidence` map is a file the release
   publishes:
   - under that name;
   - with that SHA-256;
   - listed in `SHA256SUMS`;
   - with a `<file>.intoto.jsonl` bundle from the `manifest` job's
     attestation, like every other asset (058 3.2.5).

   `verify-assets` fails on a missing, empty or different evidence
   file, so `github-release` uploads them and `verify-release` checks
   them.
2. The crate SBOMs and the changelog are already both evidence and
   artifacts. They are published once, under their existing names.
3. `SHA256SUMS` lists every published file the manifest names: the
   `.crate` archives, then the artifacts, then each evidence file that is
   not already an artifact, in name order.
4. Evidence files are logs and reports from the run. They hold runner
   paths and tool versions, never a credential (058 3.3.4). Before
   writing the manifest, `manifest` and `run-manifest` run the
   credential rules of 021 3.5's archive scan (`rustev.archive-scan/1`)
   over each one, and a finding fails the job.

   The scan's local-path rule does not apply. A run's logs name runner
   paths (`deny.txt` of `v0.8.0` names `/home/runner/work/...`), and
   those leak no build machine of a person. Measured on 2026-12-08 over
   the thirty files of `v0.8.0`'s `crates` and
   `artifact-reproducibility` workflow artifacts: no credential finding.

### 3.3 The cross-runner result is bound

1. The `reproducibility` job writes the `.crate` comparison of the
   `crates` job's run `a` against `crates-rebuild` (two runners) to
   `crate-reproducibility.txt`. It writes the artifact comparison of
   031 3.9.3 to `artifact-reproducibility.json`, as today. It uploads
   both whether or not they pass, and fails the run on any difference,
   as today.
2. When `manifest` or `run-manifest` is given a run's artifacts
   directory (a tagged run or a dry run), both files are required in the
   evidence directory and named in `evidence`. A local candidate without
   artifacts writes neither and keeps the limitation that already marks
   it unpublishable (`family_artifacts::MISSING`).
3. `compare.txt`, the comparison of two packagings on one runner, stays
   in `evidence` as well.

### 3.4 The signing record is published

1. `manifest` and `run-manifest` write `allowed_signers` into the
   evidence directory from the record built into `rustev-release`. That
   record is what `tag` verified the tag against (058 3.1.1). Both name
   it in `evidence`, so 3.2 publishes and attests it.
2. The verification documentation names the places to confirm the key
   (3.7):
   - the owner's SSH signing keys on GitHub, at
     `GET /users/bartekus/ssh_signing_keys`. On 2026-12-08 this listed
     the key as `m1pro64-sign`.
   - GitHub's `verification.verified` for the tag object, which was
     `true` with reason `valid` for `v0.8.0`.
   - the file's history in the repository.
3. **What this proves and what it does not.** The published record lets
   a stranger run `git verify-tag` against the same key the run accepted,
   and shows that the key is registered to the owner's GitHub account.

   It does not prove that the owner holds the key or signed willingly.
   It does not prove the account was uncompromised. It does not prove
   that a key absent from the record was never valid. Trust in the key
   rests on GitHub's account binding and on its history. The attestation
   over the file proves only that the run published these bytes.

### 3.5 A crate is compared before its upload

1. In `publish-crates`, for each crate the index does not list, the run
   first packages it from the tagged checkout with `cargo package
   --locked --no-verify -p <name>`. The checkout has every tracked file
   at the commit time, as today.
2. The run compares the resulting `.crate` file's SHA-256 with the
   manifest's.
3. A difference stops the run before `cargo publish` runs. The error
   names the crate and both digests, the crate is not recorded as
   published, and no later crate is attempted.
4. Equal digests are followed by `cargo publish --locked -p <name>`, as
   today. Afterwards the run polls the index until it lists the run's
   checksum (058 3.3.1, unchanged).
5. Why `--no-verify`: verification builds the unpacked package and does
   not change its bytes. The check costs one packaging per crate, not
   one build. `cargo publish` still verifies before it uploads.
6. **Residual risk.** `cargo publish` packages once more after the
   check. The check and the upload use the same command on the same
   checkout, toolchain and index state within seconds, so a difference
   between them is unlikely. The after-upload check of 058 3.3.1 still
   catches one.

### 3.6 The toolchain a verifier rebuilds with

1. `candidate.sh` writes `toolchain.txt` into the evidence directory.
   For each packaging run, `a` and `b`, it holds the output of `rustc
   -vV` and `cargo -vV`, run in that run's worktree.
2. `manifest` and `run-manifest` read `toolchain.txt` and refuse to write
   a manifest when the first line of either run's `rustc -vV` differs
   from `toolchain.rustc`, or the first line of `cargo -vV` from
   `toolchain.cargo`. Both are read where the manifest is written, as
   today.
3. `toolchain.txt` is named in `evidence` and published under 3.2.
4. The manifest schema stays `rustev.release-manifest/2`. `toolchain`
   already holds `rustc`, `cargo` and `host`; this spec binds their
   values to the runs that packaged the crates and adds no field.

### 3.7 Verification documentation

`README.md` gains a section on verifying a release. It names these
steps, with commands, and says what each proves:

1. **Registry checksum.** The crate's checksum from the sparse index
   (`cksum`) or the crates.io API (`checksum`) equals the manifest's
   `packages[].sha256` and the downloaded `.crate`'s SHA-256.

   Proves the registry serves the bytes the run attested. It does not
   prove those bytes came from the tag.
2. **Attestations.** `gh attestation verify <file> --repo
   statecrafting/rustev --signer-workflow
   statecrafting/rustev/.github/workflows/release.yml --source-ref
   refs/tags/vX.Y.Z`, for the `.crate`, the manifest and each evidence
   file.

   Proves the release workflow at that tag produced the digest (SLSA
   Build Level 2). It does not prove the build is reproducible or the
   source is sound.
3. **Signed tag.** `git verify-tag` with the published `allowed_signers`,
   checked against the places of 3.4.2.

   Proves what 3.4.3 says, and no more.
4. **Rebuild.** Use the toolchain the manifest's `toolchain.rustc` and
   `toolchain.cargo` name: `rustup toolchain install <version>`, then
   `cargo +<version>`. Check out the commit that `.cargo_vcs_info.json`
   and the manifest name, run `cargo package --locked --no-verify -p
   <name>`, and compare SHA-256 with the manifest.

   Another Cargo version may produce other bytes. A difference under
   another toolchain is not evidence of tampering; one under the
   manifest's toolchain is.
5. **Evidence.** Each evidence file's SHA-256 equals the manifest's
   `evidence` entry. `crate-reproducibility.txt` and
   `artifact-reproducibility.json` show the two-runner comparisons.

   Proves what the run recorded. It does not re-run anything.

The section also lists what no step proves:

- that crates.io's `trustpub_data` is genuine (it is unsigned registry
  metadata);
- that SBOMs are complete;
- that the binaries, addons and npm tarballs reproduce outside the
  pinned builder images and runner operating systems.

## 4. Out of scope

- Moving the attest, verify and GitHub-release steps into an
  organization-wide reusable workflow. That is decided elsewhere, and
  this spec's checks move with them.
- A consumer-side verifier tool.
- Generalizing or publishing `rustev-release`.
- The `touch` step and `SOURCE_DATE_EPOCH`. They do nothing for
  `.crate` bytes on cargo 1.98.1 (measured 2026-12-08). They stay until
  it is measured that the SBOMs and other artifacts do not need them.
- Republishing or attesting evidence for releases up to `v0.8.0`, which
  stay as published.
- A new manifest schema version.

## 5. Observable negative cases

| Case | Expected |
|---|---|
| An evidence file is missing from, empty in, or different in the release directory | `verify-assets` fails naming it; `github-release` creates nothing. |
| An evidence file is not listed in `SHA256SUMS` | `verify-assets` fails. |
| An evidence file carries a token-shaped string | The credential scan fails the `manifest` job; a runner path does not. |
| A run's manifest is written without `crate-reproducibility.txt` or `artifact-reproducibility.json` | `manifest` fails. |
| `allowed_signers` in the release differs from the built-in record | `verify-assets` fails (its digest differs from the manifest's). |
| The pre-upload packaging of a crate differs from the attested `.crate` | Nothing is uploaded; the run fails naming both digests. |
| `toolchain.txt` names another `rustc` or `cargo` than the manifest job | `manifest` fails. |

## Acceptance

- Each case of section 5 is shown by a test of `rustev-release`.
- A `release.yml` dry run (`workflow_dispatch`) at the implementing
  commit passes. Its `release` artifact holds every evidence file, the
  two reproducibility reports and `allowed_signers`, named in the
  manifest and `SHA256SUMS`.
- The first release tag after this lands is the live test of the
  attestation of the new assets, `github-release`'s upload of them and
  3.5's comparison before upload. Until that run passes, implementation
  stays `in-progress`.
- `make gate` passes.

## Verification

Run by `make verify` once implemented. Offline.

```verify:cli
# 3.2 to 3.6 and section 5: evidence assets, the bound reports, the
# signing record, the pre-upload comparison and the toolchain binding.
cargo test -p rustev-release --locked --test tagged --test manifests --test release_workflow
```

## Implementation record

Planned increments, each its own pull request:

1. `rustev-release` and `candidate.sh`: 3.2, 3.3.2, 3.4.1, 3.5 and 3.6,
   with their tests.
2. `release.yml`: the `reproducibility` and `manifest` wiring of 3.2 and
   3.3. Workflow-only; needs the owner's review exception and signature.
3. `README.md`: the verification section of 3.7.

2026-12-08, increment 1 (`rustev-release` and `candidate.sh`).
`manifest::required_evidence` names the evidence of 021 3.8 plus
`toolchain.txt` and `allowed_signers`, and, when a run's artifacts are
given, `crate-reproducibility.txt` and `artifact-reproducibility.json`
(3.3.2). `manifest`/`run-manifest` write `allowed_signers` from the
built-in record (3.4.1), refuse a toolchain other than the packaging
runs' (`toolchain_problems`, 3.6) and a credential in any evidence file
(`evidence_credentials`, 3.2.4). `SHA256SUMS` lists each evidence file
that is not an artifact (`evidence_only`, 3.2.3), and `verify-assets`
requires each with its digest and bundle (3.2.1). `candidate.sh` writes
`toolchain.txt` from each packaging worktree. Tests in
`tests/tagged.rs` cover section 5's evidence, toolchain and credential
rows. Not yet wired into `release.yml` (increment 2), so no run has
produced these assets.
2026-12-08, increment 1b (3.5, `rustev-release`). `Publisher` gains
`check_before_upload`, which `publish_items` calls for each absent item
before `publish`; an error returns at once, so nothing of that item is
uploaded or recorded and no later item is tried. The crates.io publisher
runs `cargo package --locked --no-verify -p <name>` in the checkout,
after removing any earlier `<target>/package/<file>`, and
`packaged_matches` compares the result's SHA-256 with the attested one.
npm uploads the run's tarball itself and compares nothing. Measured at
`v0.8.0` with every sibling resolved from crates.io: `rustev-core` and
the facade `rustev`, each packaged alone, give their published SHA-256,
so the condition the check runs under at upload time reproduces the
attested bytes. The file compared is `<name>-<version>.crate`
(`packaged_file`), and a release set naming any other file is refused
before anything is removed or read. `target_directory` moved from `main.rs` to the library,
unchanged. Tests: `tests/tagged.rs`. No release has run it.

2026-12-08, increment 2 (`release.yml`, 3.2 and 3.3). `reproducibility`
writes the cross-runner `.crate` comparison to
`crate-reproducibility.txt` (printed, and failing the job on any
difference as before) and uploads it beside
`artifact-reproducibility.json` in the `artifact-reproducibility`
artifact, whatever the result. `manifest` downloads that artifact into
its evidence directory and copies every file the manifest names in
`evidence` into the release directory, which the existing step attests
file by file. Workflow-only; needs increment 1's `rustev-release` to
write and check the new evidence.

2026-12-08, increment 3 (`README.md`, 3.7). "Verifying a crate from
crates.io" gives the four steps with commands and what each proves and
does not, names the evidence and reports a release carries from the
first release after 0.8.0, and lists what no step proves. Every command
was run against `v0.8.0` on 2026-12-08 in an empty directory, `git` with
no user configuration: the manifest, the downloaded `.crate` and the
crates.io API agree on `d0ad6b11...20b2`; `gh attestation verify` exits
0, with and without `--bundle` on the downloaded bundle; `git verify-tag` with the tag's `allowed_signers` reports a good
signature, and the key is among the owner's GitHub signing keys; `cargo
+1.98.1 package --locked --no-verify -p rustev-contract` at the tag gives
the same SHA-256. The "Releases" paragraph no longer calls the manifest
signed: since 058 it is attested, and the tag is signed.

2026-12-11, verification wiring. 076 joins `VERIFIED_SPECS` in the
`Makefile` and the `integrations-plans` acceptance group of
`scripts/acceptance/verify.py`, beside 031 and 075 whose release tooling
it shares; its declared command (the `tagged`, `manifests` and
`release_workflow` tests of `rustev-release`) passed locally with
`spec-spine verify 076`. The release dry run and the first release tag
remain before `complete`.

2026-12-11, release dry run (Acceptance item 2). `release.yml` run 48908527352 (`workflow_dispatch`, a dry run) at `89dba390`
passed. Its `release` artifact holds `crate-reproducibility.txt` (13
`.crate` archives byte-identical between the two packaging runs),
`artifact-reproducibility.json` (38 pairs, none differing),
`allowed_signers` and `toolchain.txt` (both runs on rustc and cargo
1.100.1), beside the evidence of 021 3.8. The manifest's `evidence` names
24 files; each is in the artifact and in `SHA256SUMS` with the digest the
manifest gives. A dry run attests and publishes nothing, so `implementation`
moves to `in-progress`, not `complete`: the first release tag after this
remains the live test of the attestation of these assets, of
`github-release`'s upload of them and of 3.5's comparison before upload
(Acceptance item 3).

**Complete, 2026-12-12: the `v0.8.1` release run (Acceptance item 3).**
The signed tag `v0.8.1` on `main` commit `b46e4afd` (#634) started
`release.yml` run 49001096617, the first release tag after this spec. It
exercised live what the dry run could not:

- 3.2: `github-release` uploaded the evidence assets to the release
  (154 assets): `crate-reproducibility.txt` (13 archives byte-identical),
  `artifact-reproducibility.json` (38 pairs, no problem),
  `allowed_signers`, `toolchain.txt`, `release-manifest.json` and
  `SHA256SUMS`, each with its `.intoto.jsonl` build-provenance
  attestation (73 attestation bundles in all), and `verify-release`
  passed over the published assets.
- 3.5: `publish-crates` compared each crate's `cargo package` output with
  the attested `.crate` before its upload and published all 13 at
  `0.8.1`; a difference would have stopped the job before that crate.
- 3.1: npm publication was unchanged and published `0.8.1`.

The run's `qualify` stage failed on the image step of the two glibc
platforms, a harness defect outside this spec (spec 060's record,
2026-12-12, #635); `qualify.yml` run 49020555262 (harness from `main`, 056 3.5) recorded `v0.8.1`
`qualified` on all seven platforms and attached its `qualification-`
assets, requalifying it with the
corrected harness. Every Acceptance item is met; this closes the spec.

## Owner decisions (2026-12-09)

1. **Ratification.** This spec changes what 021, 031 and 058 require. It
   takes effect only when the owner ratifies it.
2. **The npm fallback while npm/cli#9969 is open: option (C).** The
   fallback stays until 068 3.5's two conditions hold (3.1). Removing it
   now would stop every release on npm's timeline; removing it without a
   probe would leave each release partially published. The owner asked
   that the token be confirmed granular, publish-only, scoped to the
   `@rustev` packages and expiring; that is checked outside this spec.
3. **Probe endpoint: no.** The probe existed only to make removal safe.
   A release gate does not depend on an endpoint npm does not document
   as stable. The probe and its pull request (#621) are withdrawn.
