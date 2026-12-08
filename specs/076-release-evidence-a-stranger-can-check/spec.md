---
id: "076-release-evidence-a-stranger-can-check"
title: "Release evidence a stranger can check (amends 021, 031, 058 and 068)"
status: draft
implementation: pending
created: "2026-12-08"
summary: >
  An amendment of approved specs 021 (3.8, 3.9), 031 (3.9.3, 3.9.5,
  3.9.6), 058 (3.2, 3.3, 3.4) and 068 (3.5) that closes six gaps an
  assessment of 2026-12-08 found between what a release run checks and
  what a stranger holding only public data can check. npm publication
  uses trusted publishing alone and the `NPM_TOKEN` fallback of A-87 is
  removed, with a probe that fails the run before any crate is uploaded
  when npm refuses the exchange; the candidate evidence files the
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
  - "068-qualification-requires-npm-provenance"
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
  - "068-qualification-requires-npm-provenance"
references:
  - { unit: { kind: file, path: "docs/decisions/00-founding-decisions.md" }, role: context }
  - { unit: { kind: file, path: "README.md" }, role: context }
obligations:
  - id: "R-1"
    kind: requirement
    text: "`publish-npm` authenticates only through npm trusted publishing: no job of `release.yml` reads `secrets.NPM_TOKEN` or any other registry secret, and a refused exchange fails the job."
    anchor: "3-1-npm-through-trusted-publishing-only"
  - id: "R-2"
    kind: requirement
    text: "Before `publish-crates` uploads anything, a release run proves that npm's trusted-publishing exchange succeeds for every npm member of the release set, and fails otherwise."
    anchor: "3-1-npm-through-trusted-publishing-only"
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
    text: "No check of specs 021, 031, 058 or 068 is removed or weakened; each requirement here adds a check or a published file."
    anchor: "2-territory"
---

# 076: Release evidence a stranger can check (amends 021, 031, 058 and 068)

Draft: a proposal for the owner, and no claim about code.

## 1. Purpose

The owner reads rustev as the reference that the family's other
repositories are measured against. An assessment on 2026-12-08 followed a
published crate, `rustev-contract` 0.8.0, from the registry back to its
tag using public data only, and found that the run checks more than a
stranger can. The rebuild itself held: `cargo package --locked
--no-verify` of `v0.8.0` on another host and architecture gave
`d0ad6b11...20b2`, the index `cksum`, the manifest's SHA-256 and the
attested subject. Six gaps remain:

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

- the `publish-npm` and `publish-crates` steps;
- the `manifest`, `reproducibility`, `github-release` and `verify-release` jobs of `.github/workflows/release.yml`;
- `rustev-release`'s `manifest`, `run-manifest` and `verify-assets`;
- `candidate.sh`;
- the verification section of `README.md`.

Every check that exists today stays (I-1). Each requirement here adds a
file, a comparison or a refusal.

Rules for the texts this amends:

- The texts of 021, 031, 058 and 068 are not edited. Each gains a
  sentence in its implementation record when the change that implements
  this spec lands, as 075 did for 010 and 042.
- A-87's publication half is superseded only as 3.1 says. Its rule that
  a version public without npm provenance fails the run (058 3.5.2)
  stays.

No spec claims a workflow file as an authority unit in this corpus, so
the `amends` edge to 058 carries the `release.yml` changes. Each such
change needs the owner's review-exception approval, like every workflow
edit.

## 3. Requirements

### 3.1 npm through trusted publishing only

1. `publish-npm` publishes each tarball with `npm publish --provenance`
   through npm trusted publishing alone. The step that writes an
   `.npmrc` from `NPM_TOKEN`, and every `NPM_TOKEN` environment entry,
   are removed. `release_workflow.rs` again asserts that no job reads a
   registry secret, as 068 3.5 anticipated.
2. When npm refuses the exchange, `npm publish` fails and so does the
   job. Nothing retries with another credential.
3. **Probe before any upload.** Crates are published first (layer order,
   031 3.1). A refused exchange in `publish-npm` would therefore leave
   every crate public and no npm package: the `partially published`
   state of 021 3.1, on every release while npm/cli#9969 is open.

   So a job `npm-probe`, gated by the `npm-publish` Environment and
   needed by `publish-crates`, requests the job's OIDC token with
   audience `npm:registry.npmjs.org`. It then asks npm's exchange
   endpoint for a publish token for each npm member of the release set,
   discarding each token unused. Any refusal fails the run before
   anything is uploaded, naming the package and npm's answer.

   The probe runs for release tags only. A candidate and a dry run
   publish nothing and skip it, as they skip `approve`.
4. Once this lands, the owner deletes the `NPM_TOKEN` secret of the
   `npm-publish` Environment and revokes the token on npm. Nothing in
   the repository reads it after this change.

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
| npm refuses the trusted-publishing exchange for one member | `npm-probe` fails naming it; no crate or package is uploaded. |
| A job of `release.yml` reads `secrets.NPM_TOKEN` | `release_workflow.rs` fails. |
| An evidence file is missing from, empty in, or different in the release directory | `verify-assets` fails naming it; `github-release` creates nothing. |
| An evidence file is not listed in `SHA256SUMS` | `verify-assets` fails. |
| An evidence file carries a token-shaped string | The credential scan fails the `manifest` job; a runner path does not. |
| A run's manifest is written without `crate-reproducibility.txt` or `artifact-reproducibility.json` | `manifest` fails. |
| `allowed_signers` in the release differs from the built-in record | `verify-assets` fails (its digest differs from the manifest's). |
| The pre-upload packaging of a crate differs from the attested `.crate` | Nothing is uploaded; the run fails naming both digests. |
| `toolchain.txt` names another `rustc` or `cargo` than the manifest job | `manifest` fails. |

## Acceptance

- Each case of section 5 is shown by a test of `rustev-release`, except
  the `npm-probe` refusal. That needs npm and a release tag; its live
  test is the first release after this lands.
- A `release.yml` dry run (`workflow_dispatch`) at the implementing
  commit passes. Its `release` artifact holds every evidence file, the
  two reproducibility reports and `allowed_signers`, named in the
  manifest and `SHA256SUMS`.
- The first release tag after this lands is the live test of 3.1, the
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
   3.3, and `npm-probe` with the removal of the fallback (3.1).
   Workflow-only; needs the owner's review exception.
3. `README.md`: the verification section of 3.7.

2026-12-08, increment 2b (`release.yml`, 3.1). The `.npmrc` step and
every `NPM_TOKEN` entry of `publish-npm` are removed; `release_workflow.rs`
asserts that no job reads a secret. A job `npm-probe` (needs `approve`,
Environment `npm-publish`, `id-token: write`) requests the job's OIDC
token for the audience `npm:registry.npmjs.org` and posts it to
`https://registry.npmjs.org/-/npm/v1/oidc/token/exchange/package/<name>`
for each npm member, with the name escaped as npm's CLI escapes it
(`lib/utils/oidc.js`, read 2026-12-08); a 2xx answer carrying a `token`
is acceptance, and the answer is never printed. `publish-crates` needs
`npm-probe`. A dry run and a candidate skip both, as they skip
`approve`; the first release tag after this lands is the only test of
the probe and of publication without the fallback.

## Open questions for the owner

1. **Ratification.** This spec changes what 021, 031, 058 and 068
   require. It takes effect only when the owner ratifies it.
2. **The npm fallback while npm/cli#9969 is open.** The owner's rule is
   that a version public without provenance is a failed release. The
   fallback never published one: `--provenance` signs with the job's
   OIDC token on either credential, and 058 3.5.2 already fails a
   version without an attestation.

   What the fallback adds is a long-lived credential. Removing it while
   npm/cli#9969 is open means no npm package can be published until npm
   fixes the exchange. With the probe of 3.1.3 the release then fails
   before any crate is uploaded, instead of ending partially published.
   Options:

   - **(A) Remove now, with the probe.** No release can complete until
     npm fixes the exchange.
   - **(B) Remove now, without the probe.** Each release publishes its
     crates and fails at npm.
   - **(C) Keep the fallback until 068 3.5's conditions hold.**

   Recommended: (A), if the owner's rule is meant to cover credentials
   as well as provenance. Otherwise (C).
3. **Probe endpoint.** The probe relies on npm's token-exchange endpoint
   (`POST /-/npm/v1/oidc/token/exchange/package/<name>`), which npm's
   CLI uses and npm does not document as a stable API. If the owner
   prefers not to depend on it, 3.1.3 can be dropped, accepting option
   (B)'s consequence.
